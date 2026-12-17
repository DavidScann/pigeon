package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONArray;
import org.json.JSONObject;

/** Real Backend/atomic-store tests. Native replies are controlled; Android/JNI execution is not claimed. */
public final class NativeBackendTest {
    private static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
    private static String snapshot(String draft)throws Exception{
        JSONArray threads=new JSONArray().put(new JSONObject().put("id",1).put("draft",draft).put("title","one").put("messages",new JSONArray()))
            .put(new JSONObject().put("id",2).put("draft","other").put("title","two").put("messages",new JSONArray()));
        return new JSONObject().put("version",1).put("store",new JSONObject().put("threads",threads).put("selected_thread",JSONObject.NULL)).toString();
    }
    private static String draft(String snapshot)throws Exception{return new JSONObject(snapshot).getJSONObject("store").getJSONArray("threads").getJSONObject(0).getString("draft");}
    private static String projected(OrderedCoreCoordinator.Result<NativeCoreSession.Projection> result)throws Exception{return result.state.state.getJSONArray("threads").getJSONObject(0).getString("draft");}
    private static final class Api implements NativeCoreSession.NativeApi {
        final Map<Long,String> stores=new HashMap<>();
        final Map<Long,String> pending=new HashMap<>();
        long next=1;int legacy,searches,aborts,discards;boolean failCommit;
        private String ok(JSONObject value){return value.put("version",1).put("ok",true).toString();}
        public String dispatch(String input,String action){
            try{
                legacy++;
                if(!new JSONObject(action).getString("type").equals("init"))throw new AssertionError("unexpected stateless action");
                if(input.equals("corrupt"))return new JSONObject().put("version",1).put("ok",false).put("error",new JSONObject().put("code","snapshot_invalid").put("message","fixture corrupt")).toString();
                String value=input.isEmpty()?snapshot(""):input;
                return ok(new JSONObject().put("snapshot",value).put("state",new JSONObject(value).getJSONObject("store")).put("visible_thread_ids",new JSONArray().put(1).put(2)));
            }catch(Exception error){throw new RuntimeException(error);}
        }
        public String openSession(String snapshot){
            try{check(!snapshot.equals("corrupt"),"load must not open corrupt snapshot before explicit reset");long id=next++;stores.put(id,snapshot);return ok(new JSONObject().put("handle",id).put("generation",0));}
            catch(Exception error){throw new RuntimeException(error);}
        }
        public String searchSession(long handle,long generation,String query){
            check(stores.containsKey(handle)&&!pending.containsKey(handle),"search uses committed open handle");searches++;
            return ok(new JSONObject().put("generation",generation).put("visible_thread_ids",new JSONArray().put(1)));
        }
        public String prepareDraft(long handle,long generation,long thread,String text){
            try{
                check(stores.containsKey(handle)&&!pending.containsKey(handle),"draft uses one committed handle");
                if(draft(stores.get(handle)).equals(text))return ok(new JSONObject().put("generation",generation).put("changed",false));
                String nextSnapshot=snapshot(text);pending.put(handle,nextSnapshot);
                return ok(new JSONObject().put("generation",generation).put("changed",true).put("transaction",handle+1000)
                    .put("snapshot",nextSnapshot).put("projection_delta",new JSONObject().put("thread_id",thread).put("draft",text)));
            }catch(Exception error){throw new RuntimeException(error);}
        }
        public boolean commitDraft(long handle,long transaction,long generation){
            check(transaction==handle+1000&&pending.containsKey(handle),"commit matches staged transaction");
            if(failCommit)return false;stores.put(handle,pending.remove(handle));return true;
        }
        public boolean abortDraft(long handle,long transaction,long generation){aborts++;return pending.remove(handle)!=null;}
        public boolean closeSession(long handle){return !pending.containsKey(handle)&&stores.remove(handle)!=null;}
        public boolean discardSession(long handle){discards++;pending.remove(handle);return stores.remove(handle)!=null;}
    }
    private static void flush(OrderedCoreCoordinator<NativeCoreSession.Projection> core,boolean expectedFailure)throws Exception{
        CountDownLatch done=new CountDownLatch(1);Throwable[] failure=new Throwable[1];
        core.flush((value,error)->{failure[0]=error;done.countDown();});
        check(done.await(4,TimeUnit.SECONDS),"coordinator finished");
        check((failure[0]!=null)==expectedFailure,"expected failure="+expectedFailure+" actual="+failure[0]);
    }
    private static void actualBackendFailedPersistAndRetry(File directory)throws Exception{
        File file=new File(directory,"snapshot");AtomicBoolean fail=new AtomicBoolean();
        AtomicSnapshotStore disk=new AtomicSnapshotStore(file,()->"",(temporary,destination)->{
            if(fail.get())throw new IOException("deliberate atomic rename failure");
            Files.move(temporary.toPath(),destination.toPath(),java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        });
        Api api=new Api();NativeCoreSession.Backend backend=new NativeCoreSession.Backend(disk,api);
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            OrderedCoreCoordinator<NativeCoreSession.Projection> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,0);
            core.submit(CoreCommand.init(),null);flush(core,false);
            OrderedCoreCoordinator.Result<NativeCoreSession.Projection> old=core.latest();String original=disk.load();
            fail.set(true);core.stageDraft(1,"candidate",null);flush(core,true);
            check(disk.load().equals(original)&&core.latest()==old,"failed real Backend persist publishes neither disk nor projection");
            check(projected(old).equals("")&&api.aborts==1&&api.pending.isEmpty(),"old projection immutable and native transaction aborted");
            fail.set(false);core.retry();flush(core,false);
            check(draft(disk.load()).equals("candidate")&&projected(core.latest()).equals("candidate"),"retry publishes coherent durable and cached draft");
            check(projected(old).equals(""),"copy-on-write does not mutate already published state");
            int legacy=api.legacy;core.stageSearch("candidate",null);flush(core,false);
            check(api.legacy==legacy&&api.searches==1&&projected(core.latest()).equals("candidate"),"search uses handle and latest committed projection");
            backend.close();check(api.stores.isEmpty(),"explicit Backend close releases handle");
        }finally{worker.shutdownNow();}
    }
    private static void corruptLoadCanExplicitlyReset(File directory)throws Exception{
        File file=new File(directory,"corrupt");AtomicSnapshotStore disk=new AtomicSnapshotStore(file,()->"");disk.persist("corrupt");
        Api api=new Api();NativeCoreSession.Backend backend=new NativeCoreSession.Backend(disk,api);
        ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        try{
            OrderedCoreCoordinator<NativeCoreSession.Projection> core=new OrderedCoreCoordinator<>(backend,worker,Runnable::run,0);
            core.submit(CoreCommand.init(),null);flush(core,true);
            check(disk.load().equals("corrupt")&&api.stores.isEmpty(),"corrupt bytes preserved without seeded handle");
            core.reset(null);flush(core,false);
            check(projected(core.latest()).equals("")&&draft(disk.load()).equals(""),"explicit reset durable replacement is allowed");
            backend.close();
        }finally{worker.shutdownNow();}
    }
    private static void postDurableCommitFailureDiscardsBeforeReload(File directory)throws Exception{
        File file=new File(directory,"commit-fail");AtomicSnapshotStore disk=new AtomicSnapshotStore(file,()->"");
        Api api=new Api();NativeCoreSession.Backend backend=new NativeCoreSession.Backend(disk,api);
        String input=backend.load();OrderedCoreCoordinator.Result<NativeCoreSession.Projection> initial=backend.dispatch(input,CoreCommand.init());backend.persist(initial.snapshot);
        OrderedCoreCoordinator.Result<NativeCoreSession.Projection> next=backend.dispatch(initial.snapshot,CoreCommand.draft(1,"durable newer"));api.failCommit=true;
        try{backend.persist(next.snapshot);throw new AssertionError("commit must fail");}catch(IllegalStateException expected){}
        check(draft(disk.load()).equals("durable newer")&&api.discards==1&&api.stores.isEmpty()&&api.pending.isEmpty(),"post-durable commit failure discards pending native and Java caches");
        try{backend.dispatch(initial.snapshot,CoreCommand.search(""));throw new AssertionError("fatal session cannot be reused");}catch(IllegalStateException expected){}
        api.failCommit=false;String reopened=backend.load();OrderedCoreCoordinator.Result<NativeCoreSession.Projection> restored=backend.dispatch(reopened,CoreCommand.init());
        check(projected(restored).equals("durable newer"),"reload validates durable newer state");backend.close();
    }
    public static void main(String[] args)throws Exception{
        File directory=Files.createTempDirectory("native-real-backend").toFile();
        actualBackendFailedPersistAndRetry(directory);System.out.println("PASS actual Backend atomic persist failure / immutable projection / abort / retry / handle search");
        corruptLoadCanExplicitlyReset(directory);System.out.println("PASS actual Backend corrupt load preserves bytes / explicit reset remains durable");
        postDurableCommitFailureDiscardsBeforeReload(directory);System.out.println("PASS actual Backend post-durable commit failure discards native pending and Java cache / reload");
    }
}
