package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextWatcher;
import android.util.Log;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import org.json.JSONArray;
import org.json.JSONObject;

/** Test-only separate package. Real EditText/TextWatcher/JNI/JSON/disk; never loads the user's demo file. */
public final class InputBenchmarkActivity extends Activity {
    private static final String FIXTURE_HASH="93c77f6dac5356b5b2dda4504be529e5411bbf9671bc9292a37fec0dc3f339a2";
    private static final int SAMPLES=32;
    private final Handler main=new Handler(Looper.getMainLooper());
    private final JSONArray results=new JSONArray();
    private TextView status;
    private EditText editor;
    private String fixture;
    private int caseIndex;
    private long began;
    private long lastCallbackEnded;
    private final List<Long> callbacks=new ArrayList<>();
    private final List<Long> viewEvents=new ArrayList<>();
    private TextWatcher watcher;
    private OrderedCoreCoordinator<NativeCoreSession.Projection> coordinator;
    private ScheduledExecutorService worker;
    private BenchBackend backend;

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout root=new LinearLayout(this);root.setOrientation(LinearLayout.VERTICAL);root.setPadding(24,80,24,24);
        status=new TextView(this);status.setText("Isolated native 10k benchmark. Controlled EditText changes; no Messenger account.");root.addView(status);
        editor=new EditText(this);editor.setHint("Controlled native benchmark input");root.addView(editor);
        Button run=new Button(this);run.setText("Run matched input benchmark");root.addView(run);
        run.setOnClickListener(v->{run.setEnabled(false);prepare();});setContentView(root);
    }
    private void prepare() {
        status.setText("Generating fixed fixture off UI thread…");
        new Thread(()->{
            try {
                try (java.io.InputStream input=getAssets().open("fixture-10000.json"); java.io.ByteArrayOutputStream bytes=new java.io.ByteArrayOutputStream()) {
                    byte[] buffer=new byte[16384]; int count;
                    while((count=input.read(buffer))!=-1)bytes.write(buffer,0,count);
                    fixture=new String(bytes.toByteArray(),StandardCharsets.UTF_8);
                }
                String hash=hash(fixture);
                if(!hash.equals(FIXTURE_HASH))throw new IllegalStateException("Fixture identity mismatch "+hash);
                Log.i("NativeInputBench","FIXTURE "+hash+" bytes="+fixture.getBytes(StandardCharsets.UTF_8).length);
                main.post(this::nextCase);
            }catch(Exception error){failed(error);}
        },"bench-fixture").start();
    }
    private void nextCase() {
        if(caseIndex==4){finishReport();return;}
        boolean baseline=caseIndex%2==0;boolean search=caseIndex>=2;
        callbacks.clear();viewEvents.clear();
        if(watcher!=null)editor.removeTextChangedListener(watcher);editor.setText("");
        backend=new BenchBackend(baseline,caseIndex);backend.snapshot=fixture;
        worker=Executors.newSingleThreadScheduledExecutor();
        coordinator=new OrderedCoreCoordinator<>(backend,worker,r->main.post(r),120);
        Runnable changed;
        if(baseline) changed=()->{
            try {
                CoreCommand command=search?CoreCommand.search(editor.getText().toString()):CoreCommand.draft(1,editor.getText().toString());
                OrderedCoreCoordinator.Result<NativeCoreSession.Projection> response=backend.dispatch(backend.snapshot,command);
                // Exact frozen behavior: full response parse plus commit for every edit, even unchanged search.
                backend.persist(response.snapshot);backend.snapshot=response.snapshot;
            }catch(Exception error){throw new IllegalStateException(error);}
        };
        else changed=()->{
            if(search)coordinator.stageSearch(editor.getText().toString(),null);
            else coordinator.stageDraft(1,editor.getText().toString(),null);
        };
        watcher=NativeInputCallbacks.watcher(changed,nanos->callbacks.add(nanos));editor.addTextChangedListener(watcher);
        status.setText((baseline?"BEFORE synchronous ":"AFTER worker ")+(search?"search":"draft")+" / 10,000 messages /32 events");
        began=System.nanoTime();event(0);
    }
    private void event(int index) {
        if(index==SAMPLES){
            lastCallbackEnded=System.nanoTime();
            if(caseIndex%2==0)completeCase();
            else coordinator.flush((result,error)->{if(error!=null)failed(error);else completeCase();});
            return;
        }
        StringBuilder text=new StringBuilder();for(int i=0;i<=index;i++)text.append((char)('a'+i%26));
        long start=System.nanoTime();editor.setText(text.toString());viewEvents.add(System.nanoTime()-start);
        main.postDelayed(()->event(index+1),16);
    }
    private void completeCase() {
        long completed=System.nanoTime();
        try {
            if(caseIndex<2) {
                String canonical=backend.atomic.load();
                JSONObject parsed=new JSONObject(canonical);
                String expected=editor.getText().toString();
                String actual=parsed.getJSONObject("store").getJSONArray("threads").getJSONObject(0).getString("draft");
                if(!actual.equals(expected))throw new IllegalStateException("Final canonical draft not persisted");
            }
            JSONObject row=new JSONObject().put("mode",caseIndex%2==0?"before_sync":"after_ordered_worker")
                .put("action",caseIndex>=2?"search":"set_draft").put("samples",callbacks.size())
                .put("callback_ms",quantiles(callbacks)).put("view_setText_total_ms",quantiles(viewEvents))
                .put("dispatch_count",backend.dispatches).put("persist_count",backend.persists)
                .put("jni_encode_total_ms",backend.nativeNanos/1e6).put("response_parse_total_ms",backend.parseNanos/1e6)
                .put("persist_total_ms",backend.persistNanos/1e6)
                .put("burst_through_flush_ms",(completed-began)/1e6)
                .put("last_callback_through_flush_ms",(completed-lastCallbackEnded)/1e6)
                .put("timing_note","Native/parse/persist totals include all required work; callback-only quantiles do not include async completion.16ms intended inter-event delay; actual delay is longer when before callback blocks main.");
            results.put(row);Log.i("NativeInputBench","CASE "+row.toString());
            worker.shutdown();caseIndex++;main.postDelayed(this::nextCase,300);
        }catch(Exception error){failed(error);}
    }
    private void finishReport() {
        try {
            JSONObject report=new JSONObject().put("fixture_sha256",FIXTURE_HASH).put("messages",10000).put("samples_per_case",SAMPLES)
                .put("warmup",0).put("device_pixels",new JSONArray(new int[]{getResources().getDisplayMetrics().widthPixels,getResources().getDisplayMetrics().heightPixels}))
                .put("density",getResources().getDisplayMetrics().density).put("font_scale",getResources().getConfiguration().fontScale)
                .put("cases",results).put("limitations","One four-case run, fixed order before/after, no exclusive CPU isolation, no history rendering, controlled actual EditText.setText events rather than human IME keys. Separate manual app typing is checked. No original Messenger comparison.");
            String encoded=report.toString();Log.i("NativeInputBench","REPORT "+encoded);
            new AtomicSnapshotStore(new File(getFilesDir(),"benchmark-report.json"),()->"").persist(encoded);
            status.setText("COMPLETE:4 real EditText/JNI/disk cases. Report logged as NativeInputBench REPORT.");
        }catch(Exception error){failed(error);}
    }
    private void failed(Throwable error){Log.e("NativeInputBench","FAILED",error);main.post(()->status.setText("FAILED: "+error));}
    private static JSONObject quantiles(List<Long> samples)throws Exception {
        long[] values=new long[samples.size()];for(int i=0;i<values.length;i++)values[i]=samples.get(i);Arrays.sort(values);
        JSONArray raw=new JSONArray();for(Long v:samples)raw.put(v/1e6);
        return new JSONObject().put("p50",values[(int)Math.ceil(values.length*.50)-1]/1e6)
            .put("p95",values[(int)Math.ceil(values.length*.95)-1]/1e6).put("max",values[values.length-1]/1e6).put("raw",raw);
    }
    private final class BenchBackend implements OrderedCoreCoordinator.Backend<NativeCoreSession.Projection> {
        final boolean baseline;
        final AtomicSnapshotStore atomic;
        final android.content.SharedPreferences prefs;
        String snapshot;
        long dispatches,persists,nativeNanos,parseNanos,persistNanos;
        BenchBackend(boolean baseline,int index){
            this.baseline=baseline;File file=new File(getFilesDir(),"case-"+index+".json");file.delete();
            atomic=new AtomicSnapshotStore(file,()->snapshot);
            prefs=getSharedPreferences("baseline-case-"+index,Context.MODE_PRIVATE);
        }
        @Override public String load(){return fixture;}
        @Override public OrderedCoreCoordinator.Result<NativeCoreSession.Projection> dispatch(String input,CoreCommand command)throws Exception{
            long start=System.nanoTime();String json=NativeCore.dispatch(input,NativeCoreSession.encode(command));nativeNanos+=System.nanoTime()-start;dispatches++;
            start=System.nanoTime();OrderedCoreCoordinator.Result<NativeCoreSession.Projection> result=NativeCoreSession.decode(json);parseNanos+=System.nanoTime()-start;return result;
        }
        @Override public void persist(String value)throws Exception{
            long start=System.nanoTime();
            if(baseline){if(!prefs.edit().putString("snapshot",value).commit())throw new IllegalStateException("Baseline preference commit failed");snapshot=value;}
            else atomic.persist(value);
            persistNanos+=System.nanoTime()-start;persists++;
        }
    }
    private static String hash(String text)throws Exception{
        byte[] digest=MessageDigest.getInstance("SHA-256").digest(text.getBytes(StandardCharsets.UTF_8));StringBuilder result=new StringBuilder();for(byte b:digest)result.append(String.format(Locale.ROOT,"%02x",b&255));return result.toString();
    }
    private static String fixture(){
        StringBuilder out=new StringBuilder(3040000);
        out.append("{\n  \"version\": 1,\n  \"store\": {\n    \"threads\": [\n      {\n        \"id\": 1,\n        \"title\": \"Benchmark conversation\",\n        \"initials\": \"BC\",\n        \"color\": 14271484,\n        \"online\": false,\n        \"unread_count\": 0,\n        \"messages\": [\n");
        String x="xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";
        for(int i=0;i<10000;i++){
            out.append("          {\n            \"id\": ").append(i+19).append(",\n            \"body\": \"Deterministic fixture message ").append(String.format(Locale.ROOT,"%05d",i)).append(": ").append(x)
                .append("\",\n            \"outgoing\": true,\n            \"timestamp_ms\": ").append(1700000000000L+i)
                .append(",\n            \"status\": \"LocalOnly\",\n            \"reactions\": []\n          }");
            out.append(i<9999?",\n":"\n");
        }
        return out.append("        ],\n        \"draft\": \"\"\n      }\n    ],\n    \"selected_thread\": 1,\n    \"next_message_id\": 10019\n  }\n}\n").toString();
    }
}
