package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.File;
import java.util.Iterator;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONObject;

/** One application-context session survives Activity recreation; it never retains an Activity. */
public final class NativeCoreSession {
    public static final class Projection {
        public final JSONObject state;
        public final JSONArray visible;
        Projection(JSONObject state,JSONArray visible) { this.state=state; this.visible=visible; }
    }
    private static OrderedCoreCoordinator<Projection> shared;
    public static synchronized OrderedCoreCoordinator<Projection> get(Context context) {
        if (shared==null) {
            Context app=context.getApplicationContext();
            Handler main=new Handler(Looper.getMainLooper());
            shared=new OrderedCoreCoordinator<>(new SqliteCoreBackend(app), Executors.newSingleThreadScheduledExecutor(r -> {
                Thread thread=new Thread(r,"native-core-io");thread.setDaemon(true);return thread;
            }),r -> main.post(r),120);
        }
        return shared;
    }
    /** Narrow native port permits host testing of the real Backend without loading an Android .so. */
    interface NativeApi {
        String dispatch(String snapshot,String action);
        String openSession(String snapshot);
        String searchSession(long handle,long generation,String query);
        String prepareDraft(long handle,long generation,long thread,String text);
        boolean commitDraft(long handle,long transaction,long generation);
        boolean abortDraft(long handle,long transaction,long generation);
        boolean closeSession(long handle);
        boolean discardSession(long handle);
    }
    private static final NativeApi JNI=new NativeApi() {
        public String dispatch(String snapshot,String action){return NativeCore.dispatch(snapshot,action);}
        public String openSession(String snapshot){return NativeCore.openSession(snapshot);}
        public String searchSession(long handle,long generation,String query){return NativeCore.searchSession(handle,generation,query);}
        public String prepareDraft(long handle,long generation,long thread,String text){return NativeCore.prepareDraft(handle,generation,thread,text);}
        public boolean commitDraft(long handle,long transaction,long generation){return NativeCore.commitDraft(handle,transaction,generation);}
        public boolean abortDraft(long handle,long transaction,long generation){return NativeCore.abortDraft(handle,transaction,generation);}
        public boolean closeSession(long handle){return NativeCore.closeSession(handle);}
        public boolean discardSession(long handle){return NativeCore.discardSession(handle);}
    };
    public static final class Backend implements OrderedCoreCoordinator.Backend<Projection> {
        private final AtomicSnapshotStore store;
        private final NativeApi api;
        // This backend owns one anonymous local-store partition; handles are never shared with Activities.
        private long handle;
        private long generation;
        private String committedSnapshot;
        private JSONObject committedState;
        private JSONArray visible = new JSONArray();
        private String pendingKind;
        private long pendingTransaction;
        private long pendingGeneration;
        private long pendingReplacement;
        private String pendingSnapshot;
        private JSONObject pendingState;
        private JSONArray pendingVisible;
        private long pendingDraftThread;
        private String pendingDraftText;
        private boolean fatal;

        public Backend(Context context) {
            Context app=context.getApplicationContext();
            store=new AtomicSnapshotStore(new File(app.getFilesDir(),"native-rust-snapshot.json"),
                    () -> app.getSharedPreferences("native-rust-state",Context.MODE_PRIVATE).getString("snapshot",""));
            api=JNI;
        }
        Backend(AtomicSnapshotStore store,NativeApi api) { this.store=store;this.api=api; }

        @Override public synchronized String load() throws Exception {
            requireWorker();
            if (handle != 0) {
                closeHandle(handle);
                handle=0;committedSnapshot=null;committedState=null;visible=new JSONArray();
            }
            String snapshot=store.load();
            // Return corrupt bytes unchanged: an explicit reset must still be able to replace them.
            // Normal commands validate through Rust before use; no failed load silently seeds state.
            generation=0;
            committedSnapshot=snapshot;
            committedState=null;
            visible=new JSONArray();
            fatal=false;
            return snapshot;
        }

        @Override public synchronized OrderedCoreCoordinator.Result<Projection> dispatch(String snapshot,CoreCommand command) throws Exception {
            requireWorker();
            if(fatal)throw new IllegalStateException("Native session requires process reload after an unrecoverable commit error");
            if(pendingKind!=null)throw new IllegalStateException("Native state transaction already pending");
            boolean resetInput=command.type.equals("init") && snapshot.isEmpty();
            if(!resetInput && !snapshot.equals(committedSnapshot))
                throw new IllegalStateException("Coordinator and backend snapshots diverged");
            if(command.type.equals("search")) {
                if(committedState==null)throw new IllegalStateException("Search before initial projection");
                ensureCurrent(snapshot);
                JSONObject response=stateful(api.searchSession(handle,generation,command.text));
                requireSuccess(response);
                if(response.getLong("generation")!=generation)throw new IllegalStateException("Search generation mismatch");
                visible=response.getJSONArray("visible_thread_ids");
                return new OrderedCoreCoordinator.Result<>(snapshot,new Projection(committedState,visible));
            }
            if(command.type.equals("set_draft")) {
                if(committedState==null)throw new IllegalStateException("Draft before initial projection");
                ensureCurrent(snapshot);
                JSONObject response=stateful(api.prepareDraft(handle,generation,command.thread,command.text));
                requireSuccess(response);
                if(!response.getBoolean("changed"))
                    return new OrderedCoreCoordinator.Result<>(snapshot,new Projection(committedState,visible));
                long transaction=response.getLong("transaction");
                JSONObject candidateState;
                String nextSnapshot;
                long draftThread;
                String draftText;
                try {
                    nextSnapshot=response.getString("snapshot");
                    if(!snapshot.equals(committedSnapshot) || response.getLong("generation")!=generation)
                        throw new IllegalStateException("Draft snapshot/session generation mismatch");
                    JSONObject delta=response.getJSONObject("projection_delta");
                    draftThread=delta.getLong("thread_id");draftText=delta.getString("draft");
                    if(draftThread!=command.thread || !draftText.equals(command.text))throw new IllegalStateException("Draft projection delta/action mismatch");
                    candidateState=withDraft(committedState,draftThread,draftText);
                } catch(Exception invalidCandidate) {
                    if(!api.abortDraft(handle,transaction,generation))
                        invalidCandidate.addSuppressed(new IllegalStateException("Could not abort malformed prepared draft"));
                    throw invalidCandidate;
                }
                pendingKind="draft";pendingTransaction=transaction;pendingGeneration=generation;pendingSnapshot=nextSnapshot;
                pendingDraftThread=draftThread;pendingDraftText=draftText;pendingState=candidateState;
                // The coordinator publishes this candidate as latest only after persist succeeds.
                return new OrderedCoreCoordinator.Result<>(nextSnapshot,new Projection(candidateState,visible));
            }
            OrderedCoreCoordinator.Result<Projection> result=decode(api.dispatch(snapshot,encode(command)));
            if(!result.snapshot.equals(committedSnapshot)) {
                JSONObject opened=openHandle(result.snapshot);
                pendingReplacement=opened.getLong("handle");
                pendingGeneration=opened.getLong("generation");
                pendingSnapshot=result.snapshot;pendingState=result.state.state;pendingVisible=result.state.visible;
                pendingKind="replacement";
            } else {
                ensureCurrent(result.snapshot);
                committedState=result.state.state;visible=result.state.visible;
            }
            return result;
        }

        @Override public synchronized void persist(String snapshot) throws Exception {
            requireWorker();
            if(snapshot.equals(committedSnapshot) && pendingKind==null)return;
            if(pendingKind==null || !snapshot.equals(pendingSnapshot))
                throw new IllegalStateException("Snapshot does not match the staged native transaction");
            try {
                // Durable Java snapshot first; the Rust draft remains staged until this succeeds.
                store.persist(snapshot);
            } catch(Exception failure) {
                abortPending(failure);
                throw failure;
            }
            if(pendingKind.equals("draft")) {
                final boolean committed;
                try {
                    committed=api.commitDraft(handle,pendingTransaction,pendingGeneration);
                } catch(RuntimeException | LinkageError commitFailure) {
                    invalidateAfterDurableFailure(commitFailure);
                    throw new IllegalStateException("Durable draft handle commit failed; process reload required",commitFailure);
                }
                if(!committed) {
                    IllegalStateException commitFailure=new IllegalStateException("Durable draft could not commit to its matching Rust handle");
                    invalidateAfterDurableFailure(commitFailure);
                    throw new IllegalStateException("Process reload required after durable draft commit failure",commitFailure);
                }
                generation++;
                committedSnapshot=snapshot;
                committedState=pendingState; // Candidate was validated before persistence; assignment cannot fail.
                clearPending();
                return;
            }
            long old=handle;
            handle=pendingReplacement;
            pendingReplacement=0;
            generation=pendingGeneration;
            committedSnapshot=snapshot;
            committedState=pendingState;
            visible=pendingVisible;
            clearPending();
            if(old!=0 && old!=handle)api.closeSession(old);
        }

        /** Durable bytes are authoritative after this point; discard every in-memory handle/cache even if native cleanup fails. */
        private void invalidateAfterDurableFailure(Throwable primary) {
            long previous=handle;
            fatal=true;handle=0;generation=0;committedSnapshot=null;committedState=null;visible=new JSONArray();clearPending();
            try { if(previous!=0 && !api.discardSession(previous))throw new IllegalStateException("Could not discard invalidated Rust session"); }
            catch(Throwable closeFailure) { primary.addSuppressed(closeFailure); }
        }

        /** Explicit release after the coordinator has drained; process death also discards all handles. */
        public synchronized void close() {
            if(handle==0)return;
            if(pendingKind!=null) {
                if(pendingKind.equals("draft"))api.abortDraft(handle,pendingTransaction,pendingGeneration);
                if(pendingKind.equals("replacement"))closeHandle(pendingReplacement);
                clearPending();
            }
            closeHandle(handle);handle=0;committedSnapshot=null;committedState=null;visible=new JSONArray();
        }

        private void ensureCurrent(String snapshot) throws Exception {
            if(handle==0) {
                JSONObject opened=openHandle(snapshot);handle=opened.getLong("handle");generation=opened.getLong("generation");committedSnapshot=snapshot;return;
            }
            if(!snapshot.equals(committedSnapshot))
                throw new IllegalStateException("Coordinator and Rust session snapshots diverged");
        }
        /** Copy only the projection envelope, thread array and target thread; retain immutable nested message data. */
        private static JSONObject withDraft(JSONObject state,long thread,String text) throws Exception {
            if(state==null)throw new IllegalStateException("Draft projection before state initialization");
            JSONObject next=new JSONObject();JSONArray source=state.getJSONArray("threads");JSONArray threads=new JSONArray();int matches=0;
            Iterator<String> stateKeys=state.keys();
            while(stateKeys.hasNext()) {
                String key=stateKeys.next();
                if(!key.equals("threads"))next.put(key,state.get(key));
            }
            for(int i=0;i<source.length();i++) {
                JSONObject item=source.getJSONObject(i);
                if(item.optLong("id")==thread) {
                    matches++;
                    JSONObject updated=new JSONObject();boolean hadDraft=false;Iterator<String> keys=item.keys();
                    while(keys.hasNext()) {String key=keys.next();if(key.equals("draft")){updated.put(key,text);hadDraft=true;}else updated.put(key,item.get(key));}
                    if(!hadDraft)updated.put("draft",text);
                    threads.put(updated);
                } else threads.put(item);
            }
            if(matches!=1)throw new IllegalStateException("Draft thread missing or duplicated in cached projection");
            next.put("threads",threads);return next;
        }
        private JSONObject openHandle(String snapshot) throws Exception {
            JSONObject response=stateful(api.openSession(snapshot));requireSuccess(response);return response;
        }
        private static JSONObject stateful(String json) throws Exception {
            if(json==null)throw new IllegalStateException("Native stateful bridge returned null");
            JSONObject response=new JSONObject(json);
            if(response.optInt("version")!=1)throw new IllegalStateException("Invalid stateful bridge version");
            return response;
        }
        private static void requireSuccess(JSONObject response) throws Exception {
            if(response.optBoolean("ok"))return;
            JSONObject error=response.optJSONObject("error");
            String message=error==null?"Invalid stateful response":error.optString("message");
            String code=error==null?"":error.optString("code");
            if(CoreActionRejected.isActionCode(code))throw new CoreActionRejected(code,message);
            throw new IllegalStateException(message);
        }
        private void closeHandle(long value) {
            if(value!=0 && !api.closeSession(value))throw new IllegalStateException("Could not close Rust session handle");
        }
        private void abortPending(Exception primary) {
            try {
                if("draft".equals(pendingKind)) {
                    if(!api.abortDraft(handle,pendingTransaction,pendingGeneration))
                        throw new IllegalStateException("Could not abort staged Rust draft");
                } else if("replacement".equals(pendingKind))closeHandle(pendingReplacement);
            } catch(RuntimeException abortFailure) { primary.addSuppressed(abortFailure); }
            clearPending();
        }
        private void clearPending() {
            pendingKind=null;pendingTransaction=0;pendingGeneration=0;pendingReplacement=0;
            pendingSnapshot=null;pendingState=null;pendingVisible=null;pendingDraftThread=0;pendingDraftText=null;
        }
    }
    private static void requireWorker() {
        if (Looper.myLooper()==Looper.getMainLooper()) throw new IllegalStateException("Native state I/O must run off the UI thread");
    }
    public static String encode(CoreCommand command) throws Exception {
        JSONObject action=new JSONObject().put("type",command.type);
        if (command.type.equals("set_draft") || command.type.equals("send_message"))
            action.put("thread_id",command.thread).put("text",command.text);
        if (command.type.equals("send_message")) action.put("now_ms",command.now);
        if (command.type.equals("open_thread")) action.put("thread_id",command.thread);
        if (command.type.equals("search")) action.put("query",command.text);
        if (command.type.equals("toggle_reaction")) action.put("thread_id",command.thread).put("message_id",command.message).put("emoji",command.text);
        return action.toString();
    }
    public static OrderedCoreCoordinator.Result<Projection> decode(String json) throws Exception {
        JSONObject response=new JSONObject(json);
        if (response.optInt("version")!=1) throw new IllegalStateException("Invalid native response version");
        if (!response.optBoolean("ok")) {
            JSONObject error=response.optJSONObject("error");
            String message=error==null?"Invalid native response":error.optString("message");
            String code=error==null?"":error.optString("code");
            Object snapshot=response.opt("snapshot");
            if (CoreActionRejected.isActionCode(code) && snapshot instanceof String
                    && response.optJSONObject("state")!=null) {
                // Validate the failure's snapshot with the real Rust codec, not a Java schema guess.
                // Corruption, missing snapshots, ABI faults and unknown codes stay blocked.
                JSONObject probe=new JSONObject(NativeCore.dispatch((String)snapshot,"{\"type\":\"init\"}"));
                if(probe.optInt("version")==1 && probe.optBoolean("ok")
                        && snapshot.equals(probe.opt("snapshot")))
                    throw new CoreActionRejected(code,message);
            }
            throw new IllegalStateException(message);
        }
        return new OrderedCoreCoordinator.Result<>(response.getString("snapshot"),
                new Projection(response.getJSONObject("state"),response.getJSONArray("visible_thread_ids")));
    }
}
