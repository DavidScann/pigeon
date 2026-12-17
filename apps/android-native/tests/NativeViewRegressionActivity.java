package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Application;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.BaseInputConnection;
import android.widget.EditText;
import android.widget.TextView;
import org.json.JSONArray;
import org.json.JSONObject;
import java.util.ArrayList;

/** Test APK only: real production Activity and callbacks, with isolated nativebench storage. */
public final class NativeViewRegressionActivity extends Activity implements Application.ActivityLifecycleCallbacks {
    private final Handler main = new Handler(Looper.getMainLooper());
    private TextView status;
    private MainActivity app;
    private int attempts;
    private boolean opened;
    private boolean openedNameEntry;
    private boolean nameEntryRoute;
    private boolean emptyNameNext;
    private boolean emptyNameNextTapped;
    private boolean contactsGateLostFocus;
    private boolean nameEntryChecked;
    private final String sent = "T13 actual view transaction";
    private final String newer = "T13 newer composing draft";
    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        status=new TextView(this);status.setPadding(30,100,30,30);status.setText("Running actual production composer regression…");setContentView(status);
        nameEntryRoute = getIntent().getBooleanExtra("name_entry", false);
        emptyNameNext = getIntent().getBooleanExtra("empty_name_next", false);
        getApplication().registerActivityLifecycleCallbacks(this);
        startActivity(new Intent(this,MainActivity.class).putExtra("demo",!nameEntryRoute));
    }
    @Override public void onActivityResumed(Activity activity) {
        if(activity instanceof MainActivity){app=(MainActivity)activity;main.postDelayed(this::ready,100);}
    }
    private View named(View root,String name,boolean prefix) {
        CharSequence desc=root.getContentDescription();
        if(desc!=null && (prefix?desc.toString().startsWith(name):desc.toString().equals(name)))return root;
        if(root instanceof ViewGroup)for(int i=0;i<((ViewGroup)root).getChildCount();i++){
            View found=named(((ViewGroup)root).getChildAt(i),name,prefix);if(found!=null)return found;
        }
        return null;
    }
    private void ready() {
        if (nameEntryRoute) {
            nameEntryReady();
            return;
        }
        try {
            if(++attempts>100)throw new AssertionError("Production screen timed out");
            View root=app.getWindow().getDecorView();
            EditText input=(EditText)named(root,"Message (local only)",false);
            if(input==null){
                View chat=named(root,"Open chat ",true);
                if(chat!=null && !opened){opened=true;chat.performClick();}
                main.postDelayed(this::ready,100);return;
            }
            View send=named(root,"Send local message",false);
            input.requestFocus();input.setText(sent);
            send.performClick();
            if(send.isEnabled())throw new AssertionError("Send remained enabled in flight");
            send.performClick(); // Same main-loop turn: guaranteed before worker acknowledgement delivery.
            input.setText(newer);input.setSelection(4,13);
            BaseInputConnection.setComposingSpans(input.getText());
            int identity=System.identityHashCode(input);
            NativeCoreSession.get(app).flush((result,error)->{
                try {
                    if(error!=null)throw new AssertionError(error);
                    View current=named(app.getWindow().getDecorView(),"Message (local only)",false);
                    if(current!=input)throw new AssertionError("Editor rebuilt after send");
                    if(!input.getText().toString().equals(newer))throw new AssertionError("Newer exact input lost");
                    if(input.getSelectionStart()!=4 || input.getSelectionEnd()!=13)throw new AssertionError("Selection lost");
                    if(!input.hasFocus())throw new AssertionError("Focus lost");
                    if(BaseInputConnection.getComposingSpanStart(input.getText())<0)throw new AssertionError("IME composing span lost");
                    if(!send.isEnabled())throw new AssertionError("Accepted ticket never released");
                    JSONObject state=result.state.state;
                    long selected=state.getLong("selected_thread");
                    JSONArray threads=state.getJSONArray("threads");int matches=0;String draft=null;
                    for(int i=0;i<threads.length();i++){
                        JSONObject thread=threads.getJSONObject(i);
                        if(thread.getLong("id")!=selected)continue;
                        draft=thread.getString("draft");JSONArray messages=thread.getJSONArray("messages");
                        for(int j=0;j<messages.length();j++)if(messages.getJSONObject(j).getString("body").equals(sent))matches++;
                    }
                    if(matches!=1 || !newer.equals(draft))throw new AssertionError("Canonical send count="+matches+" draft="+draft);
                    done("PASS editor="+identity+" exact_text=true selection=4:13 focus=true composing=true sent_count=1 durable_draft=true");
                }catch(Throwable failure){done("FAIL "+failure);}
            });
        }catch(Throwable failure){done("FAIL "+failure);}
    }
    private void collectEditTexts(View root, ArrayList<EditText> fields) {
        if (root instanceof EditText) fields.add((EditText) root);
        if (root instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) root;
            for (int i = 0; i < group.getChildCount(); i++) collectEditTexts(group.getChildAt(i), fields);
        }
    }
    private View textNode(View root, String value) {
        if (root instanceof TextView && value.contentEquals(((TextView) root).getText())) return root;
        if (root instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) root;
            for (int i = 0; i < group.getChildCount(); i++) {
                View found = textNode(group.getChildAt(i), value);
                if (found != null) return found;
            }
        }
        return null;
    }
    private void nameEntryReady() {
        try {
            if (++attempts > 600) throw new AssertionError("Name-entry route timed out");
            if (app == null) { main.postDelayed(this::ready, 100); return; }
            View root = app.getWindow().getDecorView();
            View create = named(root, "Create new account", false);
            if (create != null && !opened) {
                opened = true;
                create.performClick();
                main.postDelayed(this::ready, 100);
                return;
            }
            View start = named(root, "Get started", false);
            if (start != null && !openedNameEntry) {
                openedNameEntry = true;
                start.performClick();
                main.postDelayed(this::ready, 100);
                return;
            }
            if (openedNameEntry && !app.hasWindowFocus()) {
                contactsGateLostFocus = true;
                main.postDelayed(this::ready, 100);
                return;
            }
            if (!contactsGateLostFocus) { main.postDelayed(this::ready, 100); return; }
            if (nameEntryChecked) {
                if (textNode(root, "Get started on Messenger with a Meta Account") == null) {
                    main.postDelayed(this::ready, 100);
                    return;
                }
                if (named(root, "Find my account", false) == null) throw new AssertionError("Registration intro action missing after Back");
                if (app.checkSelfPermission(android.Manifest.permission.READ_CONTACTS) == android.content.pm.PackageManager.PERMISSION_GRANTED) throw new AssertionError("Contacts permission was granted");
                done("PASS name_entry=true contacts_gate_dismissed=true empty_fields=true first_focus=true ime_absent=true intro_after_system_back=true contacts_granted=false empty_next=" + emptyNameNext);
                return;
            }
            View heading = textNode(root, "What's your name?");
            ArrayList<EditText> fields = new ArrayList<>();
            collectEditTexts(root, fields);
            if (heading == null || fields.size() < 2) {
                main.postDelayed(this::ready, 100);
                return;
            }
            EditText first = fields.get(0);
            EditText last = fields.get(1);
            if (first.length() != 0 || last.length() != 0) throw new AssertionError("Name fields are not empty");
            if (!first.hasFocus()) throw new AssertionError("First name is not focused");
            if (named(root, "Next", false) == null) throw new AssertionError("Next control missing");
            if (named(root, "Find my account", false) == null) throw new AssertionError("Find my account missing");
            if (android.os.Build.VERSION.SDK_INT >= 30 && root.getRootWindowInsets() != null
                    && root.getRootWindowInsets().isVisible(android.view.WindowInsets.Type.ime())) throw new AssertionError("Name-entry keyboard is visible");
            if (app.checkSelfPermission(android.Manifest.permission.READ_CONTACTS) == android.content.pm.PackageManager.PERMISSION_GRANTED) throw new AssertionError("Contacts permission was granted");
            if (!emptyNameNext) {
                nameEntryChecked = true;
                Log.i("NativeViewRegression", "READY name_entry=true empty_fields=true first_focus=true ime_absent=true awaiting_system_back=true");
            } else if (!emptyNameNextTapped) {
                // The runner taps the actual Next control after its independent blank-form check.
                Log.i("NativeViewRegression", "READY blank_next=true empty_fields=true first_focus=true ime_absent=true");
                if (textNode(root, "Please enter your first and last name.").getVisibility() == View.VISIBLE) emptyNameNextTapped = true;
            } else {
                final int invalidColor = android.graphics.Color.rgb(211, 17, 48);
                TextView error = (TextView) textNode(root, "Please enter your first and last name.");
                if (error == null || error.getVisibility() != View.VISIBLE || error.getCurrentTextColor() != invalidColor) throw new AssertionError("Required-name error missing or not red");
                for (EditText field : fields) {
                    if (field.isCursorVisible()) throw new AssertionError("Validation cursor is visible");
                    android.view.accessibility.AccessibilityNodeInfo info = field.createAccessibilityNodeInfo();
                    if (!info.isContentInvalid()) throw new AssertionError("Name field is not semantically invalid");
                    ViewGroup container = (ViewGroup) field.getParent();
                    TextView label = (TextView) container.getChildAt(0);
                    if (label.getCurrentTextColor() != invalidColor) throw new AssertionError("Name label is not red");
                    android.graphics.drawable.GradientDrawable outline = (android.graphics.drawable.GradientDrawable) container.getBackground();
                    android.graphics.Bitmap outlinePixels = android.graphics.Bitmap.createBitmap(container.getWidth(), container.getHeight(), android.graphics.Bitmap.Config.ARGB_8888);
                    outline.draw(new android.graphics.Canvas(outlinePixels));
                    if (outlinePixels.getPixel(container.getWidth() / 2, 1) != invalidColor) throw new AssertionError("Name outline is not red");
                    outlinePixels.recycle();
                }
                for (String fieldName : new String[]{"First name", "Last name"}) {
                    View icon = named(root, "Input " + fieldName + " is invalid.", false);
                    if (icon == null || icon.getVisibility() != View.VISIBLE) throw new AssertionError("Invalid indicator missing: " + fieldName);
                }
                nameEntryChecked = true;
                Log.i("NativeViewRegression", "READY empty_next=true same_name_screen=true empty_fields=true both_invalid=true red_outlines=true red_labels=true invalid_icons=true exact_error=true ime_absent=true awaiting_system_back=true");
            }
            main.postDelayed(this::ready, 100);
        } catch (Throwable failure) { done("FAIL " + failure); }
    }
    private void done(String result) {
        Log.i("NativeViewRegression",result);status.setText(result);
        getApplication().unregisterActivityLifecycleCallbacks(this);
        if(app!=null)app.finish();
    }
    @Override public void onActivityCreated(Activity a,Bundle b){}
    @Override public void onActivityStarted(Activity a){}
    @Override public void onActivityPaused(Activity a){}
    @Override public void onActivityStopped(Activity a){}
    @Override public void onActivitySaveInstanceState(Activity a,Bundle b){}
    @Override public void onActivityDestroyed(Activity a){}
}
