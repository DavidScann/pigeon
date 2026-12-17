package org.messengpui.nativeapp;

import java.io.File;
import java.nio.file.Files;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.concurrent.*;
import org.json.*;

/** Runs the actual Java Backend -> JNI -> bundled SQLite, never a fake database. */
public final class SqliteBackendTest {
    static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    static JSONObject result(String json)throws Exception{JSONObject e=new JSONObject(json);check(e.optBoolean("ok"),e.toString());return e.getJSONObject("result");}
    static JSONObject error(String json)throws Exception{JSONObject e=new JSONObject(json);check(!e.optBoolean("ok"),"expected error");return e.getJSONObject("error");}
    static JSONObject fixture()throws Exception{
        JSONArray threads=new JSONArray();
        for(int t=1;t<=110;t++){
            JSONArray messages=new JSONArray();int count=t==1?115:1;
            for(int m=1;m<=count;m++)messages.put(new JSONObject().put("id",t==1?m:1000+t).put("body",t==1?"history "+m:"hello "+t)
                .put("outgoing",false).put("timestamp_ms",1000).put("status","Received").put("reactions",new JSONArray()));
            threads.put(new JSONObject().put("id",t).put("title",t==2?"ÉCOLE Σ":"Chat "+t).put("initials","C").put("color",1)
                .put("online",false).put("unread_count",2).put("messages",messages).put("draft",""));
        }
        return new JSONObject().put("version",1).put("store",new JSONObject().put("threads",threads).put("selected_thread",JSONObject.NULL).put("next_message_id",5000));
    }
    static JSONObject thread(NativeCoreSession.Projection p,long id)throws Exception{
        JSONArray a=p.state.getJSONArray("threads");for(int i=0;i<a.length();i++)if(a.getJSONObject(i).getLong("id")==id)return a.getJSONObject(i);throw new AssertionError("thread missing "+id);
    }
    static OrderedCoreCoordinator.Result<NativeCoreSession.Projection> dispatch(SqliteCoreBackend b,String token,CoreCommand c)throws Exception{
        OrderedCoreCoordinator.Result<NativeCoreSession.Projection> r=b.dispatch(token,c);b.persist(r.snapshot);return r;
    }
    static final class CountingApi implements SqliteCoreBackend.Api {
        final SqliteCoreBackend.Api delegate=SqliteCoreBackend.JNI;int viewRequests;
        public String open(String path,String owner,String legacy,boolean create,boolean reset){return delegate.open(path,owner,legacy,create,reset);}
        public String request(long handle,long revision,String request){
            try{if("view".equals(new JSONObject(request).getString("type")))viewRequests++;}
            catch(JSONException error){throw new IllegalArgumentException("Invalid test request",error);}
            return delegate.request(handle,revision,request);
        }
        public boolean close(long handle){return delegate.close(handle);}
    }
    static void actualMigrationPagingAndMutations()throws Exception{
        File dir=Files.createTempDirectory("sqlite-backend-pages").toFile(),db=new File(dir,"local.sqlite3"),legacy=new File(dir,"legacy.json");
        byte[] original=fixture().toString().getBytes(StandardCharsets.UTF_8);Files.write(legacy.toPath(),original);
        CountingApi api=new CountingApi();
        SqliteCoreBackend b=new SqliteCoreBackend(db,"owner-a",()->new String(Files.readAllBytes(legacy.toPath()),StandardCharsets.UTF_8),api);
        String token=b.load();OrderedCoreCoordinator.Result<NativeCoreSession.Projection> r=dispatch(b,token,CoreCommand.init());
        check(r.state.visible.length()==40,"bounded first thread page");check(thread(r.state,1).optJSONArray("messages")==null,"summary excludes message history");
        check(r.state.visible.getLong(0)==1 && r.state.visible.getLong(39)==40,"tie ordering");
        String cursor=r.state.state.getString("threads_cursor");
        r=dispatch(b,r.snapshot,CoreCommand.threadsPage(cursor));check(r.state.visible.length()==40 && r.state.visible.getLong(0)==41,"stable second thread page");
        check(cursor.equals(r.state.state.opt("threads_request_cursor")) && "".equals(r.state.state.opt("threads_query")),"a page identifies the requested cursor and filter");
        NativeCoreSession.Projection secondPage=r.state;
        r=dispatch(b,r.snapshot,CoreCommand.open(1));JSONObject first=thread(r.state,1);check(first.getInt("unread_count")==0,"select clears unread");
        check(!r.state.state.has("threads_request_cursor") && cursor.equals(secondPage.state.opt("threads_request_cursor")),"refresh clears page provenance without mutating the prior result");
        JSONArray messages=first.getJSONArray("messages");check(messages.length()==40 && messages.getJSONObject(0).getLong("id")==76,"newest40 in insertion order");
        String staleMessagesCursor=r.state.state.getString("messages_cursor");NativeCoreSession.Projection initialPage=r.state;
        int viewsBeforeFirstDraft=api.viewRequests;r=dispatch(b,r.snapshot,CoreCommand.draft(1,"saved draft"));
        check(api.viewRequests==viewsBeforeFirstDraft,"first-page draft patches the bounded projection without another view query");
        check(thread(initialPage,1).getString("draft").isEmpty() && thread(r.state,1).getString("draft").equals("saved draft"),"first-page draft patch preserves immutable projections");
        int viewsBeforeStaleMessagesPage=api.viewRequests;r=dispatch(b,r.snapshot,CoreCommand.messagesPage(1,staleMessagesCursor));
        messages=thread(r.state,1).getJSONArray("messages");check(api.viewRequests==viewsBeforeStaleMessagesPage+1,"stale revision forces one fresh view before older-message paging");
        check(messages.length()==40 && messages.getJSONObject(0).getLong("id")==36,"fresh first-page cursor loads the second message page");
        staleMessagesCursor=r.state.state.getString("messages_cursor");r=dispatch(b,r.snapshot,CoreCommand.messagesPage(1,staleMessagesCursor));
        messages=thread(r.state,1).getJSONArray("messages");check(messages.length()==35 && messages.getJSONObject(0).getLong("id")==1,"third message page remains reachable");
        NativeCoreSession.Projection previous=r.state;int viewsBeforePagedDraft=api.viewRequests;r=dispatch(b,r.snapshot,CoreCommand.draft(1,"updated draft"));
        check(api.viewRequests==viewsBeforePagedDraft+1,"draft after paging refreshes to preserve the page contract");
        check(thread(previous,1).getString("draft").equals("saved draft") && thread(r.state,1).getString("draft").equals("updated draft"),"paged draft refresh preserves prior projection immutability");
        char[] over=new char[20001];Arrays.fill(over,'x');
        try{dispatch(b,r.snapshot,CoreCommand.draft(1,new String(over)));throw new AssertionError("oversize draft accepted");}catch(CoreActionRejected expected){}
        check(thread(r.state,1).getString("draft").equals("updated draft"),"oversize draft leaves prior projection");
        r=dispatch(b,r.snapshot,CoreCommand.send(1,"  unique-sent-needle  ",1));messages=thread(r.state,1).getJSONArray("messages");JSONObject sent=messages.getJSONObject(messages.length()-1);
        check(sent.getString("body").equals("unique-sent-needle") && sent.getLong("timestamp_ms")==1000,"trim and backward clock preserved");
        check(thread(r.state,1).getString("draft").isEmpty(),"send clears draft");long sentId=sent.getLong("id");
        r=dispatch(b,r.snapshot,CoreCommand.reaction(1,sentId,"❤"));messages=thread(r.state,1).getJSONArray("messages");check(messages.getJSONObject(messages.length()-1).getJSONArray("reactions").length()==1,"reaction persisted");
        String staleThreadsCursor=r.state.state.getString("threads_cursor");check(!staleThreadsCursor.isEmpty(),"next thread page is available");
        int viewsBeforeSecondDraft=api.viewRequests;r=dispatch(b,r.snapshot,CoreCommand.draft(1,"later draft"));check(api.viewRequests==viewsBeforeSecondDraft,"cached draft remains query-free");
        int viewsBeforeStaleThreadsPage=api.viewRequests;r=dispatch(b,r.snapshot,CoreCommand.threadsPage(staleThreadsCursor));check(api.viewRequests==viewsBeforeStaleThreadsPage+1,"stale revision forces one fresh view before thread paging");check(r.state.visible.length()==40 && r.state.visible.getLong(0)==41,"fresh cursor loads the next thread page");
        check(staleThreadsCursor.equals(r.state.state.opt("threads_request_cursor")),"internal cursor renewal preserves the originating UI request");
        r=dispatch(b,r.snapshot,CoreCommand.close());r=dispatch(b,r.snapshot,CoreCommand.search("  éCoLe σ  "));check(r.state.visible.length()==1 && r.state.visible.getLong(0)==2,"Unicode search matches core");
        r=dispatch(b,r.snapshot,CoreCommand.search("unique-sent-needle"));check(r.state.visible.length()==1 && r.state.visible.getLong(0)==1,"search fresh after send");
        NativeCoreSession.Projection filtered=r.state;
        r=dispatch(b,r.snapshot,CoreCommand.open(1));
        r=dispatch(b,r.snapshot,CoreCommand.messagesPage(1,r.state.state.getString("messages_cursor")));
        check(r.state.state.getString("threads_query").equals("unique-sent-needle"),"older messages retain the chat filter");
        r=dispatch(b,r.snapshot,CoreCommand.search("unique-sent-needle"));
        check(!r.state.state.optBoolean("messages_paged") && thread(r.state,1).getJSONArray("messages").length()==40,"filtered latest page");
        r=dispatch(b,r.snapshot,CoreCommand.close());
        check(r.state.visible.length()==1 && r.state.state.getString("threads_query").equals("unique-sent-needle"),"return to matching chats");
        r=dispatch(b,r.snapshot,CoreCommand.init());
        check(r.state.state.getString("threads_query").isEmpty() && filtered.state.getString("threads_query").equals("unique-sent-needle"),"init clears the filter without relabeling older projections");
        b.close();token=b.load();r=dispatch(b,token,CoreCommand.init());r=dispatch(b,r.snapshot,CoreCommand.open(1));messages=thread(r.state,1).getJSONArray("messages");
        check(messages.getJSONObject(messages.length()-1).getLong("id")==sentId,"reopen durable ID");b.close();
        check(Arrays.equals(original,Files.readAllBytes(legacy.toPath())),"legacy bytes retained after all mutations");
        System.out.println("PASS actual SQLite import/paging/order/Unicode/mutations/reopen/legacy retention");
    }
    static void corruptionResetOwnershipAndStaleHandles()throws Exception{
        File dir=Files.createTempDirectory("sqlite-backend-recovery").toFile(),db=new File(dir,"local.sqlite3");
        SqliteCoreBackend b=new SqliteCoreBackend(db,"owner-a",()->"corrupt legacy",SqliteCoreBackend.JNI);String token=b.load();
        try{dispatch(b,token,CoreCommand.init());throw new AssertionError("corrupt legacy seeded");}catch(IllegalStateException expected){}
        check(!db.exists(),"failed import leaves DB unpublished");b.reset();OrderedCoreCoordinator.Result<NativeCoreSession.Projection> r=dispatch(b,"",CoreCommand.init());b.close();
        JSONObject opened=result(NativeDatabase.open(db.getAbsolutePath(),"owner-a","",false,false));long handle=opened.getLong("handle"),revision=opened.getLong("revision");
        check(error(NativeDatabase.open(db.getAbsolutePath(),"owner-b","",false,false)).getString("code").equals("owner_mismatch"),"owner isolation");
        check(error(NativeDatabase.request(handle,revision,"{\"type\":\"view\",\"owner\":\"owner-b\"}")).getString("code").equals("owner_mismatch"),"request owner isolation");
        check(error(NativeDatabase.open(db.getAbsolutePath(),"owner-b","",true,true)).getString("code").equals("owner_mismatch"),"wrong owner reset rejected");
        result(NativeDatabase.request(handle,revision,"{\"type\":\"view\",\"owner\":\"owner-a\"}"));
        JSONObject reset=result(NativeDatabase.open(db.getAbsolutePath(),"owner-a","",true,true));
        check(error(NativeDatabase.request(handle,revision,"{\"type\":\"view\",\"owner\":\"owner-a\"}")).getString("code").equals("handle_invalid"),"reset invalidates all same-path handles");
        check(NativeDatabase.close(reset.getLong("handle")),"close reset handle");check(!NativeDatabase.close(handle),"stale close rejected");
        Files.write(db.toPath(),"broken-db-file".getBytes(StandardCharsets.UTF_8));byte[] broken=Files.readAllBytes(db.toPath());
        check(!new JSONObject(NativeDatabase.open(db.getAbsolutePath(),"owner-a","",true,false)).optBoolean("ok"),"corrupt DB fails closed");check(Arrays.equals(broken,Files.readAllBytes(db.toPath())),"corrupt DB untouched");
        reset=result(NativeDatabase.open(db.getAbsolutePath(),"owner-a","",true,true));check(NativeDatabase.close(reset.getLong("handle")),"explicit corrupt reset");
        check(Arrays.stream(dir.listFiles()).anyMatch(f->f.getName().contains("recovery")),"reset retains recovery backup");
        System.out.println("PASS actual JNI corrupt recovery/reset/owner/stale handle lifecycle");
    }
    static final class DroppedReply implements SqliteCoreBackend.Api {
        boolean drop,fail;
        String substitute;
        public String open(String p,String o,String l,boolean c,boolean r){return NativeDatabase.open(p,o,l,c,r);}
        public String request(long h,long r,String q){
            if(fail && q.contains("\"type\":\"mutate\"")){fail=false;return "{\"version\":2,\"ok\":false,\"committed\":false,\"error\":{\"code\":\"storage\",\"message\":\"injected before SQL\"}}";}
            String result=NativeDatabase.request(h,r,q);
            if(substitute!=null && q.contains("\"type\":\"mutate\"")){String reply=substitute;substitute=null;return reply;}
            if(drop && q.contains("\"type\":\"mutate\"")){drop=false;return null;}return result;
        }
        public boolean close(long h){return NativeDatabase.close(h);}
    }
    static OrderedCoreCoordinator.Result<NativeCoreSession.Projection> submit(OrderedCoreCoordinator<NativeCoreSession.Projection> c,CoreCommand command)throws Exception{
        CompletableFuture<OrderedCoreCoordinator.Result<NativeCoreSession.Projection>> f=new CompletableFuture<>();
        c.submit(command,(r,e)->{if(e!=null)f.completeExceptionally(e);else f.complete(r);});return f.get(10,TimeUnit.SECONDS);
    }
    static void coordinatorCommitPublicationAndAmbiguity()throws Exception{
        File dir=Files.createTempDirectory("sqlite-backend-coordinator").toFile(),db=new File(dir,"local.sqlite3");DroppedReply api=new DroppedReply();
        SqliteCoreBackend b=new SqliteCoreBackend(db,"owner",()->"",api);ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
        OrderedCoreCoordinator<NativeCoreSession.Projection> c=new OrderedCoreCoordinator<>(b,worker,Runnable::run,0);
        submit(c,CoreCommand.init());OrderedCoreCoordinator.Result<NativeCoreSession.Projection> before=submit(c,CoreCommand.open(1));
        api.fail=true;try{submit(c,CoreCommand.draft(1,"retry draft"));throw new AssertionError("failure expected");}catch(ExecutionException expected){}
        check(c.latest()==before && thread(before.state,1).getString("draft").isEmpty(),"failed SQL never publishes");
        c.retry();submit(c,CoreCommand.barrier());check(thread(c.latest().state,1).getString("draft").equals("retry draft"),"safe retry publishes after real commit");
        api.drop=true;before=c.latest();try{submit(c,CoreCommand.send(1,"save-once-token",2000));throw new AssertionError("lost reply expected");}catch(ExecutionException expected){check(expected.getCause() instanceof OrderedCoreCoordinator.ReloadRequired,"ambiguity requires reload");}
        check(c.latest()==before,"lost reply does not publish candidate");long dispatches=c.counts()[0];c.retry();Thread.sleep(30);check(c.counts()[0]==dispatches,"retry cannot replay uncertain send");
        CompletableFuture<Void> reloaded=new CompletableFuture<>();c.reload((r,e)->{if(e!=null)reloaded.completeExceptionally(e);else reloaded.complete(null);});reloaded.get(10,TimeUnit.SECONDS);
        JSONArray messages=thread(c.latest().state,1).getJSONArray("messages");int count=0;for(int i=0;i<messages.length();i++)if(messages.getJSONObject(i).getString("body").equals("save-once-token"))count++;
        check(count==1,"reload sees exactly one durable uncertain send");check(c.stagedDraft(1,"").equals("save-once-token"),"pending text retained for explicit choice");
        CompletableFuture<Void> closed=new CompletableFuture<>();c.close((r,e)->closed.complete(null));closed.get(10,TimeUnit.SECONDS);worker.shutdownNow();
        System.out.println("PASS actual coordinator commit publication/precommit retry/lost reply no replay/reload/cleanup");
    }
    static void malformedCommittedRepliesRequireReload()throws Exception{
        String[] envelopes={
            "{\"version\":2,\"ok\":false,\"committed\":true}",
            "{\"version\":2,\"ok\":false,\"committed\":true,\"error\":{\"code\":\"action_rejected\",\"message\":\"saved\"}}",
            "{\"version\":2,\"committed\":true}",
            "{\"version\":2,\"ok\":\"false\",\"committed\":true}",
            "{\"version\":2,\"ok\":false,\"committed\":\"false\",\"error\":{\"code\":\"storage\",\"message\":\"unknown\"}}",
            "{\"version\":2,\"ok\":false,\"committed\":false,\"error\":{\"code\":1,\"message\":\"unknown\"}}",
            "{\"version\":2,\"ok\":true}"
        };
        for(String envelope:envelopes){
            File db=new File(Files.createTempDirectory("sqlite-malformed-commit").toFile(),"local.sqlite3");DroppedReply api=new DroppedReply();
            SqliteCoreBackend b=new SqliteCoreBackend(db,"owner",()->"",api);ScheduledExecutorService worker=Executors.newSingleThreadScheduledExecutor();
            OrderedCoreCoordinator<NativeCoreSession.Projection> c=new OrderedCoreCoordinator<>(b,worker,Runnable::run,0);
            try{
                submit(c,CoreCommand.init());OrderedCoreCoordinator.Result<NativeCoreSession.Projection> before=submit(c,CoreCommand.open(1));
                api.substitute=envelope;
                try{submit(c,CoreCommand.send(1,"malformed-once",3000));throw new AssertionError("malformed reply accepted");}
                catch(ExecutionException expected){check(expected.getCause() instanceof OrderedCoreCoordinator.ReloadRequired,"malformed reply must require immediate reload: "+envelope);}
                check(c.latest()==before && !c.correctRejected(),"uncertain commit never treated as rejected action");long count=c.counts()[0];c.retry();
                check(c.counts()[0]==count,"malformed reply retry refused");
                CompletableFuture<Void> reloaded=new CompletableFuture<>();c.reload((r,e)->{if(e!=null)reloaded.completeExceptionally(e);else reloaded.complete(null);});reloaded.get(10,TimeUnit.SECONDS);
                JSONArray messages=thread(c.latest().state,1).getJSONArray("messages");int matches=0;for(int i=0;i<messages.length();i++)if(messages.getJSONObject(i).getString("body").equals("malformed-once"))matches++;
                check(matches==1,"reload sees one durable save after malformed reply");
            }finally{b.close();worker.shutdownNow();}
        }
        System.out.println("PASS seven actual postcommit malformed/error envelopes require immediate reload without replay");
    }
    public static void main(String[] args)throws Exception{actualMigrationPagingAndMutations();corruptionResetOwnershipAndStaleHandles();coordinatorCommitPublicationAndAmbiguity();malformedCommittedRepliesRequireReload();}
}
