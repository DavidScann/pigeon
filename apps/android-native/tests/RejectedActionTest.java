package org.messengpui.nativeapp;

import java.io.IOException;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicInteger;

/** Independent durability/cancellation expectations against the production queue. */
public final class RejectedActionTest {
    private static void check(boolean value,String reason) { if(!value)throw new AssertionError(reason); }
    private static final class Backend implements OrderedCoreCoordinator.Backend<String> {
        volatile String durable="saved|history";
        volatile boolean diskFailure;
        int sends;
        public String load() { return durable; }
        public OrderedCoreCoordinator.Result<String> dispatch(String snapshot,CoreCommand action) throws Exception {
            if(action.text.equals("invalid"))throw new CoreActionRejected("input_invalid","Invalid draft");
            String next=snapshot;
            if(action.type.equals("set_draft"))next=action.text+"|history";
            if(action.type.equals("send_message")){sends++;next="|history,"+action.text;}
            return new OrderedCoreCoordinator.Result<>(next,next);
        }
        public void persist(String next)throws Exception { if(diskFailure)throw new IOException("disk failure");durable=next; }
    }
    private static final class Delivery implements Executor {
        final List<Runnable> pending=Collections.synchronizedList(new ArrayList<>());
        public void execute(Runnable action){pending.add(action);}
        void reverse(){List<Runnable> copy; synchronized(pending){copy=new ArrayList<>(pending);pending.clear();}Collections.reverse(copy);for(Runnable r:copy)r.run();}
    }
    private static void settle(ScheduledExecutorService worker)throws Exception { worker.submit(()->{}).get(3,TimeUnit.SECONDS); }
    private static boolean correct(OrderedCoreCoordinator<?> core) {
        return core.correctRejected();
    }
    private static void invalidDraftAndQueuedSend()throws Exception {
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try {
            Backend backend=new Backend();Delivery delivery=new Delivery();AtomicInteger canceled=new AtomicInteger(),stale=new AtomicInteger();
            OrderedCoreCoordinator<String> core=new OrderedCoreCoordinator<>(backend,worker,delivery,10000);
            core.stageDraft(1,"invalid",(r,e)->{if(e!=null && !e.getClass().getSimpleName().equals("CommandCancelled"))stale.incrementAndGet();});
            core.submit(CoreCommand.send(1,"invalid",1),(r,e)->{if(e!=null && e.getClass().getSimpleName().equals("CommandCancelled"))canceled.incrementAndGet();else if(e!=null && !e.getClass().getSimpleName().equals("CommandCancelled"))stale.incrementAndGet();});
            settle(worker);check(core.failure() instanceof CoreActionRejected,"known action rejection retained");
            core.stageDraft(1,"latest corrected",(r,e)->{if(e!=null && !e.getClass().getSimpleName().equals("CommandCancelled"))stale.incrementAndGet();});
            check(correct(core),"explicit correction must release rejected queue without resetting history");
            settle(worker);delivery.reverse();
            check(core.failure()==null,"rejection cleared");
            check(backend.durable.equals("saved|history") && backend.sends==0,"no reset, write or canceled send during correction");
            check(core.stagedDraft(1,"lost").equals("latest corrected"),"latest pending draft retained");
            check(canceled.get()==1 && stale.get()==0,"one cancellation, no delayed old failures");
            core.stageDraft(1,"latest corrected",null);core.flush(null);settle(worker);
            check(backend.durable.equals("latest corrected|history") && backend.sends==0,"corrected draft saves; rejected send never replays");
            core.submit(CoreCommand.send(1,"new explicit send",2),null);settle(worker);
            check(backend.sends==1 && backend.durable.equals("|history,new explicit send"),"only new explicit send executes");
        }finally{worker.shutdownNow();}
    }
    private static void storageMustRetry()throws Exception {
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try {
            Backend backend=new Backend();backend.diskFailure=true;
            OrderedCoreCoordinator<String> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,10000);
            core.stageDraft(1,"keep",null);core.submit(CoreCommand.send(1,"keep",1),null);settle(worker);
            check(core.failure() instanceof IOException,"storage error remains retryable");
            check(!correct(core),"correction must not discard a failed storage transaction");
            check(backend.durable.equals("saved|history") && backend.sends==0,"durable history unchanged");
            backend.diskFailure=false;core.retry();settle(worker);
            check(backend.sends==1 && backend.durable.equals("|history,keep"),"Retry executes original send once after disk succeeds");
        }finally{worker.shutdownNow();}
    }
    private static void canceledTicketCannotSettleNewSend() {
        final String[] text={"old body"};final boolean[] enabled={true};AtomicInteger clears=new AtomicInteger();
        List<NativeSendCallbacks.Acknowledgement> acknowledgements=new ArrayList<>();
        NativeSendCallbacks callbacks=new NativeSendCallbacks(new NativeSendCallbacks.Editor(){
            public String text(){return text[0];}
            public void clear(){clears.incrementAndGet();text[0]="";}
            public void sendEnabled(boolean value){enabled[0]=value;}
        },(body,ack)->acknowledgements.add(ack));
        check(callbacks.send(),"first send starts");
        text[0]="corrected body";callbacks.changed();
        NativeSendCallbacks.Acknowledgement old=acknowledgements.get(0);old.cancel();
        check(enabled[0] && text[0].equals("corrected body") && clears.get()==0,"cancellation releases pending send without clearing native text");
        check(callbacks.send(),"user explicitly resubmits corrected body");
        old.cancel();old.complete(true);
        check(!enabled[0] && !callbacks.send() && clears.get()==0,"old cancellation/acceptance cannot settle or duplicate new send");
        acknowledgements.get(1).complete(true);
        check(enabled[0] && clears.get()==1,"only corrected send acceptance clears its unchanged editor");
    }
    public static void main(String[] args)throws Exception {
        invalidDraftAndQueuedSend();System.out.println("PASS rejected head / cancel send / corrected input / stale failures / history");
        storageMustRetry();System.out.println("PASS storage retry preserves transaction and sends once");
        canceledTicketCannotSettleNewSend();System.out.println("PASS canceled ticket / preserved text / late callbacks / explicit new send");
        check(!CoreActionRejected.isActionCode("snapshot_invalid") && !CoreActionRejected.isActionCode("internal_error"),"corruption and unknown failure must never be discarded");
    }
}
