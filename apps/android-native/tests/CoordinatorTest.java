package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executor;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/** Run with plain javac/java; no Android, JSON or Rust stubs are needed for ordering expectations. */
public final class CoordinatorTest {
    private static final class View {
        final String draft;
        final List<String> sent;
        View(String draft,List<String> sent){this.draft=draft;this.sent=sent;}
    }
    private static final class Backend implements OrderedCoreCoordinator.Backend<View> {
        volatile String durable="";
        volatile boolean fail;
        volatile CountDownLatch persistStarted;
        volatile CountDownLatch allowPersist;
        final List<String> calls=Collections.synchronizedList(new ArrayList<>());
        final List<String> sent=new ArrayList<>();
        String draft="";
        @Override public String load(){return durable;}
        @Override public OrderedCoreCoordinator.Result<View> dispatch(String snapshot,CoreCommand command){
            check(!Thread.currentThread().getName().equals("main"),"dispatch off caller thread");
            calls.add(command.type+":"+command.text);
            // Parse the last accepted model rather than trusting a failed candidate.
            String currentDraft=snapshot.isEmpty()?"":snapshot.split("\\|",-1)[0];
            List<String> nextSent=new ArrayList<>(sent);
            if(command.type.equals("set_draft"))currentDraft=command.text;
            if(command.type.equals("send_message")){nextSent.add(command.text);currentDraft="";}
            String next=(command.type.equals("search") || command.type.equals("init"))?snapshot:currentDraft+"|"+String.join(",",nextSent);
            return new OrderedCoreCoordinator.Result<>(next,new View(currentDraft,nextSent));
        }
        @Override public void persist(String value)throws Exception{
            if(persistStarted!=null){persistStarted.countDown();allowPersist.await(3,TimeUnit.SECONDS);persistStarted=null;}
            if(fail)throw new IOException("deliberate disk failure");
            durable=value;draft=value.split("\\|",-1)[0];
            String messages=value.substring(value.indexOf('|')+1);
            sent.clear();if(!messages.isEmpty())sent.addAll(Arrays.asList(messages.split(",")));
        }
    }
    private static final class Delivery implements Executor {
        final List<Runnable> pending=Collections.synchronizedList(new ArrayList<>());
        @Override public void execute(Runnable action){pending.add(action);}
        void backwards(){List<Runnable> copy=new ArrayList<>(pending);pending.clear();Collections.reverse(copy);for(Runnable r:copy)r.run();}
    }
    private static void check(boolean condition,String expectation){if(!condition)throw new AssertionError(expectation);}
    private static void await(CountDownLatch latch,String reason)throws Exception{check(latch.await(4,TimeUnit.SECONDS),reason);}
    private static void settle(ScheduledExecutorService worker)throws Exception{worker.submit(()->{}).get(4,TimeUnit.SECONDS);}
    private static void flush(OrderedCoreCoordinator<View> core)throws Exception{
        CountDownLatch done=new CountDownLatch(1);
        core.flush((state,failure)->{check(failure==null,"successful flush");done.countDown();});await(done,"flush completed");
    }
    private static void consecutiveEditsAndBarriers()throws Exception{
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            Backend backend=new Backend();OrderedCoreCoordinator<View> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,2000);
            core.stageDraft(1,"a",null);core.stageDraft(1,"ab",null);core.stageDraft(1,"abc",null);
            core.submit(CoreCommand.send(1,"abc",1),null);
            core.stageDraft(1,"after",null);core.stageDraft(1,"after2",null);flush(core);
            check(backend.calls.equals(Arrays.asList("set_draft:abc","send_message:abc","set_draft:after2")),"coalesce consecutive edits, never cross send barrier");
            check(core.latest().state.draft.equals("after2") && backend.sent.equals(Arrays.asList("abc")),"new edit survives earlier send");
            check(core.counts()[0]==3 && core.counts()[1]==3,"three real transactions");
        }finally{worker.shutdownNow();}
    }
    private static void failedHeadPreservesTextAndBlocksSend()throws Exception{
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            Backend backend=new Backend();backend.fail=true;
            OrderedCoreCoordinator<View> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,2000);
            CountDownLatch failed=new CountDownLatch(1);
            core.stageDraft(1,"keep me",null);core.submit(CoreCommand.send(1,"keep me",1),null);
            core.flush((value,error)->{if(error!=null)failed.countDown();});await(failed,"dependent barrier receives failure");
            check(backend.durable.isEmpty() && core.latest()==null,"failed commit never publishes candidate");
            check(backend.calls.equals(Arrays.asList("set_draft:keep me")),"failed head blocks send");
            check(core.stagedDraft(1,"lost").equals("lost"),"send boundary hides obsolete native draft staging");
            core.stageDraft(1,"newer",null);
            check(core.stagedDraft(1,"lost").equals("newer"),"latest unsaved native input retained behind failed barrier");
            backend.fail=false;core.retry();flush(core);
            check(backend.sent.equals(Arrays.asList("keep me")) && core.latest().state.draft.equals("newer"),"retry preserves send/newer edit order");
        }finally{worker.shutdownNow();}
    }
    private static void failedDraftDoesNotPublishCandidateProjection()throws Exception{
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            Backend backend=new Backend();OrderedCoreCoordinator<View> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,0);
            core.stageDraft(1,"durable",null);flush(core);
            check(core.latest().state.draft.equals("durable"),"initial durable draft projection published");
            backend.fail=true;CountDownLatch failed=new CountDownLatch(1);
            core.stageDraft(1,"candidate",null);
            core.flush((state,error)->{if(error!=null)failed.countDown();});await(failed,"draft persist failure delivered");
            check(backend.durable.equals("durable|"),"failed draft leaves durable snapshot unchanged");
            check(core.latest().state.draft.equals("durable"),"failed draft candidate projection is never published");
            backend.fail=false;core.retry();flush(core);
            check(backend.durable.equals("candidate|"),"retry persists staged draft");
            check(core.latest().state.draft.equals("candidate"),"candidate projection publishes after durable retry");
        }finally{worker.shutdownNow();}
    }
    private static void delayedFlushNeverOverwritesNewerEdit()throws Exception{
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            Backend backend=new Backend();backend.persistStarted=new CountDownLatch(1);backend.allowPersist=new CountDownLatch(1);
            OrderedCoreCoordinator<View> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,2000);
            core.stageDraft(1,"old",null);core.submit(CoreCommand.send(1,"old",1),null);
            await(backend.persistStarted,"old draft entered slow disk commit");
            core.stageDraft(1,"new",null);core.stageDraft(1,"newest",null);
            CountDownLatch done=new CountDownLatch(1);core.flush((state,error)->done.countDown());
            backend.allowPersist.countDown();await(done,"delayed flush drained");
            check(backend.sent.equals(Arrays.asList("old")) && core.latest().state.draft.equals("newest"),"slow old persistence cannot replace later editor text");
        }finally{worker.shutdownNow();}
    }
    private static void recreationAndReorderedUiDelivery()throws Exception{
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            Backend backend=new Backend();Delivery delivery=new Delivery();
            OrderedCoreCoordinator<View> core=new OrderedCoreCoordinator<>(backend,worker,delivery,2000);
            UiRequestGate oldActivity=new UiRequestGate();long old=oldActivity.next();AtomicInteger staleRenders=new AtomicInteger();
            core.stageDraft(1,"pause draft",null);
            core.flush((state,error)->{if(oldActivity.accepts(old))staleRenders.incrementAndGet();});oldActivity.next();
            UiRequestGate newActivity=new UiRequestGate();long fresh=newActivity.next();List<String> renders=new ArrayList<>();
            core.submit(CoreCommand.init(),(state,error)->{if(newActivity.accepts(fresh))renders.add(state.state.draft);});
            settle(worker);delivery.backwards();
            check(staleRenders.get()==0 && renders.equals(Arrays.asList("pause draft")),"recreation uses ordered flush; destroyed view and reversed deliveries cannot render stale state");
            core.stageDraft(1,"latest query ignored for disk",null);flushWithDelivery(core,worker,delivery);
            long before=core.counts()[1];core.stageSearch("x",null);core.stageSearch("xy",null);core.flush(null);settle(worker);
            check(core.counts()[1]==before,"unchanged search snapshot never commits disk");
        }finally{worker.shutdownNow();}
    }
    private static void flushWithDelivery(OrderedCoreCoordinator<View> core,ScheduledExecutorService worker,Delivery delivery)throws Exception{core.flush(null);settle(worker);delivery.backwards();}
    private static void atomicMigrationAndRollback()throws Exception{
        File directory=Files.createTempDirectory("native-snapshot-test").toFile();File file=new File(directory,"snapshot");AtomicInteger legacyReads=new AtomicInteger();
        AtomicSnapshotStore store=new AtomicSnapshotStore(file,()->{legacyReads.incrementAndGet();return "legacy snapshot";});
        check(store.load().equals("legacy snapshot") && !file.exists(),"legacy preference preserved before successful import");
        store.persist("accepted canonical snapshot");
        AtomicSnapshotStore failing=new AtomicSnapshotStore(file,()->"WRONG LEGACY",(temporary,destination)->{throw new IOException("deliberate atomic rename failure");});
        try{failing.persist("must not replace accepted snapshot");throw new AssertionError("expected commit failure");}catch(IOException expected){}
        check(failing.load().equals("accepted canonical snapshot"),"failed atomic replacement retains exact previous file");
        check(!new File(file.getPath()+".pending").exists(),"failed temporary write cleaned");
        check(new AtomicSnapshotStore(file,()->"WRONG LEGACY").load().equals("accepted canonical snapshot") && legacyReads.get()==1,"restart reads canonical file; old legacy is not reimported");
        file.delete();directory.delete();
    }
    public static void main(String[] args)throws Exception{
        consecutiveEditsAndBarriers();System.out.println("PASS consecutive edits / send barrier / newer draft");
        failedHeadPreservesTextAndBlocksSend();System.out.println("PASS failed commit / retained input / retry / dependent barrier");
        failedDraftDoesNotPublishCandidateProjection();System.out.println("PASS failed native draft projection stays unpublished until durable retry");
        delayedFlushNeverOverwritesNewerEdit();System.out.println("PASS delayed persistence / newer edit ordering");
        recreationAndReorderedUiDelivery();System.out.println("PASS pause / recreation / reversed UI delivery / search no disk");
        atomicMigrationAndRollback();System.out.println("PASS one-time legacy migration / atomic rollback / restart");
    }
}
