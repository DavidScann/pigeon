package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Looper;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.json.JSONArray;
import org.json.JSONObject;

/** One Rust SQLite writer. Java retains bounded pages, never a durable snapshot. */
final class SqliteCoreBackend implements OrderedCoreCoordinator.Backend<NativeCoreSession.Projection> {
    interface Api {
        String open(String path,String owner,String legacy,boolean create,boolean reset);
        String request(long handle,long revision,String request);
        boolean close(long handle);
    }
    interface Legacy { String read() throws Exception; }
    static final Api JNI=new Api() {
        public String open(String p,String o,String l,boolean c,boolean r){return NativeDatabase.open(p,o,l,c,r);}
        public String request(long h,long r,String q){return NativeDatabase.request(h,r,q);}
        public boolean close(long h){return NativeDatabase.close(h);}
    };
    private static final int PAGE_SIZE=40;
    private final File path;
    private final String owner;
    private final Legacy legacy;
    private final Api api;
    private long handle,revision;
    private String query="";
    private NativeCoreSession.Projection projection;
    private boolean fatal,resetRequested,pagingCursorsStale;

    SqliteCoreBackend(Context context) {
        Context app=context.getApplicationContext();
        path=new File(app.getFilesDir(),"native-local.sqlite3");
        owner="anonymous-local-demo-v1";
        legacy=()->{
            File old=new File(app.getFilesDir(),"native-rust-snapshot.json");
            // Never rewrite old file/preferences: retain import/recovery evidence.
            return old.exists()?new String(Files.readAllBytes(old.toPath()),StandardCharsets.UTF_8)
                :app.getSharedPreferences("native-rust-state",Context.MODE_PRIVATE).getString("snapshot","");
        };
        api=JNI;
    }
    SqliteCoreBackend(File path,String owner,Legacy legacy,Api api){this.path=path;this.owner=owner;this.legacy=legacy;this.api=api;}
    private static void worker(){if(Looper.myLooper()==Looper.getMainLooper())throw new IllegalStateException("Database I/O must run off UI thread");}
    @Override public synchronized String load() throws Exception {
        worker();
        // Opening is deferred until dispatch, so Reset also works after corruption/open failure.
        close();fatal=false;revision=0;projection=null;pagingCursorsStale=false;
        return "db:unopened";
    }
    @Override public synchronized void reset() {worker();close();resetRequested=true;fatal=false;projection=null;pagingCursorsStale=false;}
    @Override public synchronized void close() {
        long old=handle;handle=0;
        if(old!=0 && !api.close(old))throw new IllegalStateException("Could not release database handle");
    }
    private void open() throws Exception {
        if(handle!=0)return;
        boolean reset=resetRequested;
        JSONObject opened=reply(api.open(path.getAbsolutePath(),owner,reset || path.exists()?"":legacy.read(),true,reset),false);
        handle=opened.getLong("handle");revision=opened.getLong("revision");
        if(handle<=0 || revision<0 || !owner.equals(opened.getString("owner")))throw new IllegalStateException("Invalid database session identity");
        resetRequested=false;
    }
    @Override public synchronized OrderedCoreCoordinator.Result<NativeCoreSession.Projection> dispatch(String token,CoreCommand command) throws Exception {
        worker();
        if(fatal)throw new OrderedCoreCoordinator.ReloadRequired("Reload saved conversations before continuing");
        open();
        if(command.type.equals("init")){query="";refresh();return result();}
        if(command.type.equals("search")){query=command.text;refresh();return result();}
        if(command.type.equals("threads_page")){
            String cursor=command.text;
            if(pagingCursorsStale){refresh();cursor=currentCursor("threads_cursor");if(cursor==null)return result();}
            JSONObject page=request(new JSONObject().put("type","threads").put("query",query).put("cursor",cursor).put("limit",PAGE_SIZE),false).getJSONObject("threads");
            projection=threadPage(page);
            projection.state.put("threads_paged",true).put("threads_request_cursor",command.text);
            return result();
        }
        if(command.type.equals("messages_page")){
            String cursor=command.text;
            if(pagingCursorsStale){
                refresh();
                if(projection==null || projection.state.optLong("selected_thread")!=command.thread){fatal=true;throw new OrderedCoreCoordinator.ReloadRequired("Selected thread changed; reload message history");}
                cursor=currentCursor("messages_cursor");if(cursor==null)return result();
            }
            JSONObject page=request(new JSONObject().put("type","messages").put("thread",command.thread).put("cursor",cursor).put("limit",PAGE_SIZE),false).getJSONObject("messages");
            projection=messagePage(page);projection.state.put("messages_paged",true);return result();
        }
        JSONObject mutation=new JSONObject();
        String type=command.type.equals("open_thread")?"select":command.type.equals("send_message")?"send":command.type;
        mutation.put("type",type);
        if(command.thread!=0)mutation.put("thread",command.thread);
        if(type.equals("set_draft") || type.equals("send"))mutation.put("text",command.text);
        if(type.equals("send"))mutation.put("now_ms",command.now);
        if(type.equals("toggle_reaction"))mutation.put("message",command.message).put("emoji",command.text);
        final JSONObject committed;
        try {committed=request(new JSONObject().put("type","mutate").put("mutation",mutation),true);}
        catch(OrderedCoreCoordinator.ReloadRequired e){fatal=true;throw e;}
        // Any projection failure occurs after COMMIT: do not replay the mutation on Retry.
        try {
            revision=committed.getLong("revision");
            if(!command.type.equals("set_draft") || !patchDraftProjection(command.thread,command.text))refresh();
            else pagingCursorsStale=currentCursor("threads_cursor")!=null || currentCursor("messages_cursor")!=null;
        }catch(Exception | LinkageError e){fatal=true;throw new OrderedCoreCoordinator.ReloadRequired("Change saved; reload conversations to continue",e);}
        return result();
    }
    /** Draft writes change one field in the bounded cached page; avoid a redundant SQLite view query. */
    private boolean patchDraftProjection(long threadId,String draft) throws Exception {
        if(projection==null || projection.state.optBoolean("threads_paged") || projection.state.optBoolean("messages_paged"))return false;
        JSONArray current=projection.state.optJSONArray("threads");
        if(current==null)return false;
        JSONArray updated=new JSONArray();boolean found=false;
        for(int i=0;i<current.length();i++){
            JSONObject thread=current.getJSONObject(i);
            if(thread.optLong("id")==threadId){updated.put(new JSONObject(thread.toString()).put("draft",draft));found=true;}
            else updated.put(thread);
        }
        if(!found)return false;
        JSONObject state=new JSONObject();java.util.Iterator<String> keys=projection.state.keys();
        while(keys.hasNext()){
            String key=keys.next();state.put(key,"threads".equals(key)?updated:projection.state.get(key));
        }
        projection=new NativeCoreSession.Projection(state,projection.visible);
        return true;
    }
    @Override public synchronized void persist(String token) {
        // Coordinator compatibility only: SQLite already committed, Java writes no file.
        if(!token.equals("db:"+revision))throw new IllegalStateException("Database revision token mismatch");
    }
    private OrderedCoreCoordinator.Result<NativeCoreSession.Projection> result(){return new OrderedCoreCoordinator.Result<>("db:"+revision,projection);}
    private JSONObject request(JSONObject input,boolean mutation) throws Exception {
        input.put("owner",owner);
        final String response;
        try {response=api.request(handle,revision,input.toString());}
        catch(RuntimeException | LinkageError e){if(mutation)throw new OrderedCoreCoordinator.ReloadRequired("Save outcome unknown; reload before retry",e);throw e;}
        try {return reply(response,mutation);}
        catch(OrderedCoreCoordinator.ReloadRequired e){fatal=true;throw e;}
    }
    private JSONObject reply(String response,boolean mutation) throws Exception {
        final boolean committed;
        final String code,message;
        try {
            JSONObject envelope=new JSONObject(response);
            if(envelope.getInt("version")!=2)throw new IllegalStateException("Invalid database reply version");
            Object ok=envelope.get("ok");
            if(!(ok instanceof Boolean))throw new IllegalStateException("Invalid database success flag");
            if(envelope.has("committed") && !(envelope.get("committed") instanceof Boolean))
                throw new IllegalStateException("Invalid database commit flag");
            if((Boolean)ok)return envelope.getJSONObject("result");
            Object flag=envelope.get("committed");
            if(!(flag instanceof Boolean))throw new IllegalStateException("Missing database commit flag");
            committed=(Boolean)flag;
            JSONObject error=envelope.getJSONObject("error");
            Object errorCode=error.get("code"),errorMessage=error.get("message");
            if(!(errorCode instanceof String) || !(errorMessage instanceof String))
                throw new IllegalStateException("Invalid database error fields");
            code=(String)errorCode;message=(String)errorMessage;
        } catch(Exception malformed) {
            if(mutation)throw new OrderedCoreCoordinator.ReloadRequired("Save outcome unknown; reload before retry",malformed);
            throw malformed;
        }
        // Commit uncertainty always wins over an action/storage error classification.
        if(committed || code.equals("revision_stale") || code.equals("cursor_stale") || code.equals("reload_required") || code.equals("handle_invalid"))
            throw new OrderedCoreCoordinator.ReloadRequired(message);
        if(code.equals("action_rejected"))throw new CoreActionRejected("core_error",message);
        throw new IllegalStateException(message);
    }
    private String currentCursor(String key) {
        if(projection==null)return null;
        Object value=projection.state.opt(key);
        return value instanceof String && !((String)value).isEmpty()?(String)value:null;
    }
    private void refresh() throws Exception {
        JSONObject data=request(new JSONObject().put("type","view").put("query",query).put("limit",PAGE_SIZE),false);
        NativeCoreSession.Projection next=threadPage(data.getJSONObject("threads"));
        JSONObject messages=data.optJSONObject("messages");
        projection=next;
        if(messages!=null)projection=messagePage(messages);
        pagingCursorsStale=false;
    }
    private NativeCoreSession.Projection threadPage(JSONObject page) throws Exception {
        verifyRevision(page);
        JSONArray threads=page.getJSONArray("items"),ids=new JSONArray();
        for(int i=0;i<threads.length();i++)ids.put(threads.getJSONObject(i).getLong("id"));
        JSONObject state=new JSONObject().put("selected_thread",page.get("selected_thread")).put("threads",threads)
            .put("threads_query",query).put("threads_cursor",page.opt("next_cursor")).put("messages_cursor",JSONObject.NULL);
        return new NativeCoreSession.Projection(state,ids);
    }
    private NativeCoreSession.Projection messagePage(JSONObject page) throws Exception {
        verifyRevision(page);
        JSONObject selected=new JSONObject(page.getJSONObject("thread").toString()).put("messages",page.getJSONArray("items"));
        JSONArray old=projection==null?new JSONArray():projection.state.getJSONArray("threads"),threads=new JSONArray();boolean found=false;
        for(int i=0;i<old.length();i++){JSONObject item=old.getJSONObject(i);if(item.getLong("id")==selected.getLong("id")){threads.put(selected);found=true;}else threads.put(item);}
        if(!found)threads.put(selected);
        JSONObject state=new JSONObject().put("selected_thread",selected.getLong("id")).put("threads",threads)
            .put("threads_query",projection==null?JSONObject.NULL:projection.state.opt("threads_query"))
            .put("threads_cursor",projection==null?JSONObject.NULL:projection.state.opt("threads_cursor")).put("messages_cursor",page.opt("next_cursor"));
        return new NativeCoreSession.Projection(state,projection==null?new JSONArray():projection.visible);
    }
    private void verifyRevision(JSONObject page)throws Exception{if(page.getLong("revision")!=revision)throw new OrderedCoreCoordinator.ReloadRequired("Page belongs to a different database revision");}
}
