package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import org.json.JSONArray;
import org.json.JSONObject;

/** Android Views shell. The local demo is a projection of the shared Rust ChatStore. */
public final class MainActivity extends Activity {
    /** The public repository. Empty until it is public: a private one answers "not found". */
    private static final String SOURCE_CODE = "";
    private static final int BLUE = Color.rgb(8, 102, 255);
    private static final int INK = Color.rgb(17, 17, 17), QUIET = Color.rgb(104, 106, 110);
    private static final String LOG_IN = "Log in with Facebook";
    private static final int MUTED = Color.rgb(106, 109, 113);
    private SharedPreferences preferences;
    private OrderedCoreCoordinator<NativeCoreSession.Projection> core;
    private final UiRequestGate uiRequests = new UiRequestGate();
    private boolean errorVisible;
    private boolean resumedBefore;
    private JSONObject state;
    private JSONArray visibleIds = new JSONArray();
    private boolean demo;
    private AlertDialog inboxPrompt;
    private RetainedInboxState pendingInbox;
    private NativeInboxView inboxView;
    private String inboxAccount;
    private String authRoute = "login";
    private String searchQuery = "";
    private FrameLayout loginRoot;
    private ScrollView loginScroller;
    private TextView loginSubmit;
    private NativeLoginCoordinator loginCoordinator;
    private long loginAttachment;
    private boolean loginResumed;
    private AlertDialog loginResultDialog;
    private ListView chatRows;
    private NativeChatAdapters.Chats chatAdapter;
    private final NativeListViewport chatViewport=new NativeListViewport();
    private long liveThread = -1;
    private ListView threadMessages;
    private NativeChatAdapters.Messages messageAdapter;
    private final NativeListViewport messageViewport=new NativeListViewport();
    private long renderedMessageLast;
    private long chatAnchorId;
    private int chatAnchorTop;
    private String renderedChatQuery="";
    private NativeSendCallbacks liveSend;
    private float scale = 1f;
    private int viewportHeight;

    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        DarkMode.attach(this, base);
    }
    private boolean night() {
        return (getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
                == android.content.res.Configuration.UI_MODE_NIGHT_YES;
    }
    /** The first screen follows Dark mode; the offline demo is always light. */
    private void colorBars(boolean dark) {
        getWindow().setStatusBarColor(dark ? Color.BLACK : Color.WHITE);
        getWindow().setNavigationBarColor(dark ? Color.BLACK : Color.WHITE);
        int flags = View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
        if (!dark) flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        getWindow().getDecorView().setSystemUiVisibility(flags);
    }
    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        colorBars(false);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE | WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        preferences = getSharedPreferences("native-rust-state", Context.MODE_PRIVATE);
        demo = getIntent().getBooleanExtra("demo", false) || preferences.getBoolean("local_demo", false);
        // A returning user needs neither the demo database nor the password form.
        if (saved == null && !demo && !MessengerSyncState.signingOut && SyncRestartReceiver.wanted(this)) {
            startActivity(new android.content.Intent(this, WebSessionStatusActivity.class)
                    .putExtra(WebSessionStatusActivity.EXTRA_CHATS, true));
            finish();
            return;
        }
        loginCoordinator = NativeLoginSession.get(this);
        if (saved == null || !saved.containsKey("native.navigation.demo")) {
            if (demo) enterDemo(); else showLogin();
            return;
        }
        demo = saved.getBoolean("native.navigation.demo", false);
        Object retained = getLastNonConfigurationInstance();
        if (demo && saved.getBoolean("native.navigation.local_inbox", false)
                && retained instanceof RetainedInboxState) {
            pendingInbox = (RetainedInboxState) retained;
        }
        if (demo) enterDemo(); else showLogin();
    }

    @Override protected void onSaveInstanceState(Bundle saved) {
        super.onSaveInstanceState(saved);
        saved.putBoolean("native.navigation.demo", demo);
        // Only the route flag goes into the Bundle. A cold start must select a local account again.
        saved.putBoolean("native.navigation.local_inbox", demo && (inboxView != null || pendingInbox != null));
    }

    private static final class RetainedInboxState {
        final String account;
        final NativeInboxController.SavedState state;

        RetainedInboxState(String account, NativeInboxController.SavedState state) {
            this.account = account;
            this.state = state;
        }
    }

    @Override public Object onRetainNonConfigurationInstance() {
        if (demo && inboxView != null) return new RetainedInboxState(inboxAccount, inboxView.saveState());
        // Another rotation can happen before the asynchronous demo initialization returns.
        if (demo && pendingInbox != null) return pendingInbox;
        return super.onRetainNonConfigurationInstance();
    }

    private int px(float reference) { return Math.round(reference * scale); }
    private int dp(float value) { return Math.round(value * getResources().getDisplayMetrics().density); }
    private GradientDrawable rounded(int fill, int stroke, float radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(fill);
        shape.setCornerRadius(radius);
        if (stroke != 0) shape.setStroke(Math.max(1, px(3)), stroke);
        return shape;
    }
    private TextView text(String value, float size, int color, boolean bold) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextColor(color);
        view.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(size));
        view.setTypeface(Typeface.create("sans-serif", bold ? Typeface.BOLD : Typeface.NORMAL));
        view.setIncludeFontPadding(false);
        view.setGravity(Gravity.CENTER_VERTICAL);
        return view;
    }
    private void place(FrameLayout parent, View view, float x, float y, float width, float height) {
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(px(width), px(height));
        params.leftMargin = px(x);
        params.topMargin = px(y);
        parent.addView(view, params);
    }
    private int authContentWidth() {
        View decor = getWindow().getDecorView();
        int width = decor.getWidth();
        if (width <= 0) width = getResources().getDisplayMetrics().widthPixels;
        android.view.WindowInsets insets = decor.getRootWindowInsets();
        int left = insets == null ? 0 : Math.max(insets.getSystemWindowInsetLeft(), insets.getStableInsetLeft());
        int right = insets == null ? 0 : Math.max(insets.getSystemWindowInsetRight(), insets.getStableInsetRight());
        return NativeAuthLayoutPolicy.contentWidth(width, left, right, getResources().getDisplayMetrics().density);
    }
    private ScrollView.LayoutParams authCanvasParams(int width) {
        ScrollView.LayoutParams params = new ScrollView.LayoutParams(width, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.gravity = Gravity.CENTER_HORIZONTAL;
        return params;
    }
    private TextView loginButton(String label) {
        TextView button = text(label, 44, Color.WHITE, false);
        button.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        button.setGravity(Gravity.CENTER);
        button.setBackground(rounded(Color.rgb(0, 100, 224), 0, px(66)));
        button.setContentDescription(label);
        button.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override public void onInitializeAccessibilityNodeInfo(View host, android.view.accessibility.AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(host, info);
                info.setClassName(android.widget.Button.class.getName());
            }
        });
        return button;
    }

    private void showLogin() {
        closeLocalInbox();
        detachLogin();
        uiRequests.next();
        detachComposer();
        demo = false;
        authRoute = "login";
        hideAuthKeyboard();
        preferences.edit().putBoolean("local_demo", false).apply();
        loginScroller = new ScrollView(this);
        configureResponsiveScroller(loginScroller);
        loginRoot = new FrameLayout(this);
        colorBars(night());
        loginRoot.setBackgroundColor(night() ? Color.BLACK : Color.WHITE);
        loginScroller.setBackgroundColor(night() ? Color.BLACK : Color.WHITE);
        loginRoot.setFocusableInTouchMode(true);
        // Focus rests here so no control starts focused; with a keyboard Android would gray the whole screen.
        if (android.os.Build.VERSION.SDK_INT >= 26) loginRoot.setDefaultFocusHighlightEnabled(false);
        loginScroller.addView(loginRoot, authCanvasParams(authContentWidth()));
        setContentView(loginScroller);
        loginRoot.post(() -> {
            if (isDestroyed() || demo || !"login".equals(authRoute) || loginRoot == null || loginScroller == null) return;
            int contentWidth = authContentWidth();
            loginRoot.setLayoutParams(authCanvasParams(contentWidth));
            scale = contentWidth / 1080f;
            viewportHeight = Math.max(0, loginScroller.getHeight() - loginScroller.getPaddingTop() - loginScroller.getPaddingBottom());
            buildLogin();
        });
    }
    /** One way in: Meta's own page asks for the account, and has its own ways to recover or create one. */
    private void linkSource(TextView note) {
        android.text.SpannableStringBuilder words = new android.text.SpannableStringBuilder(note.getText()).append(' ');
        int start = words.length();
        words.append("Here’s the source code.");
        words.setSpan(new android.text.style.URLSpan(SOURCE_CODE), start, words.length(), 0);
        note.setText(words);
        note.setMovementMethod(android.text.method.LinkMovementMethod.getInstance());
    }
    private void buildLogin() {
        loginRoot.removeAllViews();
        float fullHeight = NativeAuthLayoutPolicy.loginCanvasHeight(viewportHeight, Math.round(1080 * scale));
        int ink = night() ? Color.rgb(228, 230, 235) : INK, quiet = night() ? Color.rgb(176, 179, 184) : QUIET;
        PigeonView logo = new PigeonView(this, night());
        logo.setContentDescription("Pigeon logo. Long press for local offline demo.");
        logo.setOnClickListener(v -> logo.flap());
        logo.setOnLongClickListener(v -> { new AlertDialog.Builder(this).setTitle("Local offline demo").setMessage("Open sample chats backed by Rust on this device. This does not sign in and cannot send messages to Messenger.").setNegativeButton("Cancel", null).setPositiveButton("Open local demo", (dialog, which) -> enterDemo()).show(); return true; });
        TextView name = loginText("Pigeon", 90, ink);
        name.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        name.setAccessibilityHeading(true);
        TextView about = loginText("As light as an avian messenger. Get it?", 44, quiet);
        loginSubmit = loginButton(LOG_IN);
        loginSubmit.setOnClickListener(v -> submitLogin());
        TextView note = loginText("Pigeon does not see or store your credentials.", 38, quiet);
        if (!SOURCE_CODE.isEmpty()) linkSource(note);
        View[] rows = {logo, name, about, loginSubmit, note};
        float logoTop = fullHeight * .24f, buttonTop = fullHeight - 400;
        float[] tops = {logoTop, logoTop + 336, logoTop + 470, buttonTop, buttonTop + 170};
        float[] heights = {276, 116, 64, 132, 110};
        for (int i = 0; i < rows.length; i++) place(loginRoot, rows[i], i == 0 ? 402 : 72, tops[i], i == 0 ? 276 : 936, heights[i]);
        attachLogin();
        if (largeAuthText()) {
            prepareLargeAuthText(loginRoot);
            flowLargeAuthRows(loginRoot, rows, tops, heights, new float[]{0, 60, 24, 90, 40});
        }
        loginRoot.requestFocus();
    }
    private TextView loginText(String value, float size, int color) {
        TextView view = text(value, size, color, false);
        view.setGravity(Gravity.CENTER);
        view.setLineSpacing(px(8), 1f);
        return view;
    }
    /** Personal chats use Meta's web session; the password is typed on Meta's page, never here. */
    private void submitLogin() {
        if(loginAttachment==0 || demo || !"login".equals(authRoute))return;
        hideAuthKeyboard();
        // The status screen signs in first when no session is saved, then connects read-only.
        startActivity(new android.content.Intent(this, WebSessionStatusActivity.class));
    }
    private void attachLogin(){
        if(loginCoordinator==null || loginSubmit==null || loginAttachment!=0 || !loginResumed || demo || !"login".equals(authRoute))return;
        loginAttachment=loginCoordinator.attach((busy,result)->{
            if(isDestroyed() || demo || !"login".equals(authRoute))return;
            loginSubmit.setEnabled(!busy);loginSubmit.setAlpha(busy?.55f:1f);
            loginSubmit.setText(busy?"Signing in…":LOG_IN);
            loginSubmit.setContentDescription(busy?"Signing in":LOG_IN);
            if(result!=null){
                if(loginResultDialog!=null)loginResultDialog.dismiss();
                loginResultDialog=new AlertDialog.Builder(MainActivity.this).setTitle("Sign in")
                    .setMessage(result.message()).setPositiveButton("Close",null).show();
            }
        });
    }
    private void detachLogin(){
        if(loginCoordinator!=null && loginAttachment!=0)loginCoordinator.detach(loginAttachment);
        loginAttachment=0;
        if(loginResultDialog!=null){loginResultDialog.dismiss();loginResultDialog=null;}
    }
    private void hideAuthKeyboard() {
        View focus = getCurrentFocus();
        if (focus != null) ((InputMethodManager)getSystemService(INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(focus.getWindowToken(), 0);
    }

    private boolean largeAuthText() {
        return NativeAuthLayoutPolicy.requiresTextReflow(getResources().getConfiguration().fontScale);
    }
    private void scaleAuthText(TextView view) {
        float density = getResources().getDisplayMetrics().density;
        view.setTextSize(TypedValue.COMPLEX_UNIT_PX, TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_SP, view.getTextSize() / density, getResources().getDisplayMetrics()));
    }
    private void prepareLargeAuthText(View view) {
        if (!largeAuthText()) return;
        if (view instanceof TextView) scaleAuthText((TextView) view);
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) prepareLargeAuthText(group.getChildAt(i));
        }
    }
    private int measureAuthHeight(View view, int width, int minimum) {
        view.measure(View.MeasureSpec.makeMeasureSpec(Math.max(1, width), View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        return Math.max(minimum, view.getMeasuredHeight());
    }
    private void flowLargeAuthRows(FrameLayout page, View[] rows, float[] preferredTops, float[] minimumHeights, float[] gaps) {
        int count = rows.length;
        int[] tops = new int[count], heights = new int[count], spaces = new int[count];
        boolean[] visible = new boolean[count];
        for (int i = 0; i < count; i++) {
            FrameLayout.LayoutParams params = (FrameLayout.LayoutParams) rows[i].getLayoutParams();
            tops[i] = px(preferredTops[i]);
            spaces[i] = px(gaps[i]);
            visible[i] = rows[i].getVisibility() != View.GONE;
            heights[i] = visible[i] ? measureAuthHeight(rows[i], params.width, px(minimumHeights[i])) : 0;
        }
        tops = NativeAuthLayoutPolicy.flowTops(tops, heights, spaces, visible);
        int bottom = 0;
        for (int i = 0; i < count; i++) {
            if (!visible[i]) continue;
            FrameLayout.LayoutParams params = (FrameLayout.LayoutParams) rows[i].getLayoutParams();
            params.topMargin = tops[i];
            params.height = heights[i];
            rows[i].setLayoutParams(params);
            bottom = tops[i] + heights[i];
        }
        page.setMinimumHeight(Math.max(page.getMinimumHeight(), bottom + px(120)));
    }

    private void configureResponsiveScroller(ScrollView scroller) {
        scroller.setFillViewport(true);
        scroller.setFocusable(false);
        scroller.setFocusableInTouchMode(false);
        scroller.setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        scroller.setClipToPadding(true);
        final int baseLeft = scroller.getPaddingLeft();
        final int baseRight = scroller.getPaddingRight();
        final int baseBottom = scroller.getPaddingBottom();
        scroller.setOnApplyWindowInsetsListener((view, insets) -> {
            int left = NativeWindowInsetsPolicy.safeInset(
                baseLeft, insets.getSystemWindowInsetLeft(), insets.getStableInsetLeft());
            int right = NativeWindowInsetsPolicy.safeInset(
                baseRight, insets.getSystemWindowInsetRight(), insets.getStableInsetRight());
            int imeBottom = 0;
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                imeBottom = insets.getInsets(android.view.WindowInsets.Type.ime()).bottom;
            }
            int bottom = NativeWindowInsetsPolicy.safeInset(
                baseBottom, insets.getStableInsetBottom(), imeBottom);
            if (left != view.getPaddingLeft() || right != view.getPaddingRight() || bottom != view.getPaddingBottom()) {
                view.setPadding(left, view.getPaddingTop(), right, bottom);
            }
            return insets;
        });
    }

    private void dispatch(CoreCommand command, Runnable onSuccess) {
        final long token = uiRequests.next();
        core.submit(command, (result, failure) -> {
            if (!uiRequests.accepts(token) || isDestroyed()) return;
            if (failure != null) { showCoreFailure(failure); return; }
            if (result != null) { state = result.state.state; visibleIds = result.state.visible; }
            onSuccess.run();
        });
    }
    private void showCoreFailure(Throwable failure) {
        if (failure instanceof OrderedCoreCoordinator.CommandCancelled) return;
        if (errorVisible || isDestroyed()) return;
        if (failure instanceof CoreActionRejected) {
            errorVisible=true;
            new AlertDialog.Builder(this).setTitle("Input could not be saved")
                .setMessage(failure.getMessage()+"\nEdit your text to continue. Pending actions will be canceled; existing conversations and your text are kept.")
                .setNegativeButton("Close",(dialog,which)->errorVisible=false)
                .setPositiveButton("Edit input",(dialog,which)->{
                    errorVisible=false;
                    if(core.correctRejected())uiRequests.next();
                }).setOnCancelListener(dialog->errorVisible=false).show();
            return;
        }
        if(failure instanceof OrderedCoreCoordinator.ReloadRequired){
            errorVisible=true;
            new AlertDialog.Builder(this).setTitle("Reload local conversations")
                .setMessage(failure.getMessage()+"\nA save may already be complete. Reload reads saved data without sending again. Your pending text is kept.")
                .setNegativeButton("Close",(dialog,which)->errorVisible=false)
                .setPositiveButton("Reload", (dialog, which) -> {
                    errorVisible = false;
                    setChatNavigationPending(true);
                    final long token = uiRequests.next();
                    core.reload((result, error) -> {
                        if (!uiRequests.accepts(token) || isDestroyed()) return;
                        if (error != null) {
                            setChatNavigationPending(false);
                            showCoreFailure(error);
                            return;
                        }
                        if (result != null) { state = result.state.state; visibleIds = result.state.visible; }
                        detachComposer();
                        if (state.isNull("selected_thread")) showChats();
                        else showThread(state.optLong("selected_thread"));
                    });
                }).setOnCancelListener(dialog->errorVisible=false).show();
            return;
        }
        errorVisible = true;
        new AlertDialog.Builder(this).setTitle("Local data unavailable")
            .setMessage(failure.getMessage()+"\nYour pending text is kept. Retry saves it before later actions.")
            .setNegativeButton("Close", (dialog, which) -> errorVisible=false)
            .setNeutralButton("Retry", (dialog, which) -> { errorVisible=false; core.retry(); enterDemo(); })
            .setPositiveButton("Reset sample data", (dialog, which) -> {
                errorVisible = false;
                setChatNavigationPending(true);
                final long token = uiRequests.next();
                core.reset((result, error) -> {
                    if (!uiRequests.accepts(token) || isDestroyed()) return;
                    if (error != null) {
                        setChatNavigationPending(false);
                        showCoreFailure(error);
                        return;
                    }
                    detachComposer();
                    enterDemo();
                });
            }).setOnCancelListener(dialog -> errorVisible=false).show();
    }
    private OrderedCoreCoordinator.Completion<NativeCoreSession.Projection> draftFailure() {
        final long token=uiRequests.current();
        return (result,failure) -> { if(failure!=null && uiRequests.accepts(token) && !isDestroyed())showCoreFailure(failure); };
    }
    private EditText chatSearch;
    private void requestSearch() { requestChatPage(null); }
    private void requestChatPage(String cursor) {
        final String query=searchQuery;
        final NativeChatAdapters.Chats adapter=chatAdapter;
        if(adapter==null || !adapter.acceptsInput())return;
        final long token=uiRequests.next();
        chatViewport.cancel();
        adapter.showSearchStatus(false);
        OrderedCoreCoordinator.Completion<NativeCoreSession.Projection> completion=(result,failure) -> {
            if(!uiRequests.accepts(token) || isDestroyed() || !demo || adapter!=chatAdapter || !query.equals(searchQuery))return;
            if(failure!=null){adapter.showSearchStatus(true);showCoreFailure(failure);return;}
            if(result==null || !NativeChatAdapters.Chats.matchesPage(result.state.state,query,cursor)){
                adapter.showSearchStatus(true);
                return;
            }
            state=result.state.state;
            visibleIds=result.state.visible;
            renderedChatQuery=query;
            renderChatRows();
        };
        if(cursor==null)core.stageSearch(query,completion);
        else core.submit(CoreCommand.threadsPage(cursor),completion);
    }
    private void setChatNavigationPending(boolean pending){
        if(chatAdapter==null)return;
        chatAdapter.setNavigating(pending);
        chatSearch.setEnabled(!pending);
    }
    private void navigateFromChats(CoreCommand command,Runnable onSuccess){
        if(chatAdapter==null){dispatch(command,onSuccess);return;}
        // A queued selection can mark a thread read even if a later UI request hides its result.
        setChatNavigationPending(true);
        final NativeChatAdapters.Chats adapter=chatAdapter;
        final long token=uiRequests.next();
        core.submit(command,(result,failure)->{
            if(!uiRequests.accepts(token) || isDestroyed() || adapter!=chatAdapter)return;
            if(failure!=null || result==null){
                if("init".equals(command.type))adapter.showSearchStatus(true);
                setChatNavigationPending(false);
                if(failure!=null)showCoreFailure(failure);
                return;
            }
            state=result.state.state;
            visibleIds=result.state.visible;
            onSuccess.run();
        });
    }
    private void enterDemo() {
        colorBars(false);
        detachLogin();
        if (core == null) core = NativeCoreSession.get(this);
        navigateFromChats(CoreCommand.init(), () -> {
            demo = true;
            preferences.edit().putBoolean("local_demo", true).apply();
            if (pendingInbox != null) openLocalInbox(pendingInbox.account, pendingInbox.state);
            else if (state.isNull("selected_thread")) showChats();
            else showThread(state.optLong("selected_thread"));
        });
    }
    @Override protected void onPause() {
        loginResumed=false;
        if (inboxView != null) inboxView.flushDraft();
        dismissInboxPrompt();
        detachLogin();
        setChatNavigationPending(true);
        uiRequests.next();
        if (core != null) core.flush(null);
        super.onPause();
    }
    @Override protected void onResume() {
        super.onResume();
        loginResumed=true;
        if(resumedBefore && demo && inboxView == null)enterDemo();
        if(!demo && "login".equals(authRoute))attachLogin();
        resumedBefore=true;
    }
    @Override protected void onDestroy() {
        detachLogin();
        uiRequests.next();
        detachComposer();
        closeLocalInbox();
        // Application-scoped I/O keeps every queued flush; Activity destruction never shuts it down.
        super.onDestroy();
    }
    private void detachComposer() {
        if(chatRows!=null && chatAdapter!=null && chatRows.getChildAt(0)!=null){
            int position=chatRows.getFirstVisiblePosition();
            if(position>=0 && position<chatAdapter.getCount())chatAnchorId=chatAdapter.getItemId(position);
            chatAnchorTop=chatRows.getChildAt(0).getTop()-chatRows.getPaddingTop();
        }
        if (liveSend != null) liveSend.detach();
        liveSend = null;
        liveThread = -1;
        threadMessages = null;
        messageAdapter = null;
        if(chatAdapter!=null)chatAdapter.retire();
        chatSearch = null;
        chatRows = null;
        chatAdapter = null;
        chatViewport.cancel();
        messageViewport.clear();
        renderedMessageLast=0;
    }
    private LinearLayout demoPage() {
        uiRequests.next();
        detachComposer();
        scale = getResources().getDisplayMetrics().widthPixels / 1080f;
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        // Keep the same edge-to-edge window through asynchronous initialization
        // and rotation. Apply the bars exactly once, before the first dispatch.
        applyDemoInsets(root);
        setContentView(root);
        return root;
    }
    private void banner(LinearLayout root) {
        TextView warning = text("Local offline demo · Rust core · no Messenger connection", 30, Color.rgb(104,80,30), false);
        warning.setPadding(dp(16), dp(8), dp(16), dp(8));
        warning.setBackgroundColor(Color.rgb(255,247,223));
        warning.setContentDescription("Local offline demo. Rust core. No Messenger connection.");
        root.addView(warning, new LinearLayout.LayoutParams(-1, -2));
    }
    private TextWatcher watcher(Runnable change) {
        return NativeInputCallbacks.watcher(change, null);
    }
    private void showChats() {
        closeLocalInbox();
        LinearLayout root = demoPage();
        TextView title = text("Chats", 80, INK, true);
        title.setPadding(dp(20), dp(16), dp(20), dp(16));
        root.addView(title, new LinearLayout.LayoutParams(-1,-2));
        TextView localInbox = text("Open local inbox", 38, BLUE, true);
        localInbox.setGravity(Gravity.CENTER_VERTICAL);
        localInbox.setFocusable(true);
        localInbox.setPadding(dp(20), dp(8), dp(20), dp(8));
        buttonSemantics(localInbox, "Open local offline inbox");
        root.addView(localInbox, new LinearLayout.LayoutParams(-1, dp(56)));
        banner(root);
        EditText search = new EditText(this);
        search.setSingleLine(true);
        search.setHint("Search local chats");
        search.setContentDescription("Search local chats");
        search.setText(searchQuery);
        search.setTextSize(16);
        search.setPadding(dp(16),dp(8),dp(16),dp(8));
        LinearLayout.LayoutParams searchParams = new LinearLayout.LayoutParams(-1,dp(52));
        searchParams.setMargins(dp(16),dp(12),dp(16),dp(8));
        search.setBackground(rounded(Color.rgb(242,243,245),0,dp(24)));
        root.addView(search,searchParams);
        chatRows = recycledList();
        chatRows.setContentDescription("Local chat list");
        chatRows.setOnTouchListener((view,event)->{if(event.getActionMasked()==android.view.MotionEvent.ACTION_DOWN)chatViewport.cancel();return false;});
        chatSearch=search;
        chatAdapter=new NativeChatAdapters.Chats(this,listStyle(),new NativeChatAdapters.ChatActions(){
            public void open(long id){navigateFromChats(CoreCommand.open(id),()->showThread(id));}
            public void more(String cursor){requestChatPage(cursor);}
            public void first(){requestSearch();}
        });
        final NativeChatAdapters.Chats owner = chatAdapter;
        localInbox.setOnClickListener(v -> {
            if (canOpenInbox(owner) && inboxPrompt == null) {
                promptLocalInboxAccount(owner);
            }
        });
        chatRows.setAdapter(chatAdapter);
        root.addView(chatRows,new LinearLayout.LayoutParams(-1,0,1));
        search.addTextChangedListener(watcher(() -> {
            if(search!=chatSearch || !chatAdapter.acceptsInput())return;
            searchQuery=search.getText().toString();
            requestSearch();
        }));
        if(searchQuery.equals(state.opt("threads_query"))){
            renderedChatQuery=searchQuery;
            renderChatRows();
        } else requestSearch();
    }

    private boolean canOpenInbox(NativeChatAdapters.Chats owner) {
        return demo && !isDestroyed() && !isFinishing() && inboxView == null
                && owner != null && owner == chatAdapter && owner.acceptsInput();
    }

    private void promptLocalInboxAccount(NativeChatAdapters.Chats owner) {
        EditText input = new EditText(this);
        input.setSingleLine(true);
        input.setSaveEnabled(false);
        input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        input.setHint("Local account ID");
        inboxPrompt = new AlertDialog.Builder(this)
            .setTitle("Open local inbox")
            .setMessage("Read an existing inbox on this device. This does not sign you in.")
            .setView(input)
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Open", (dialog, which) -> {
                if (dialog != inboxPrompt || !canOpenInbox(owner)) return;
                String account = input.getText().toString();
                if (account.isEmpty()) {
                    Toast.makeText(this, "Enter a local account ID.", Toast.LENGTH_SHORT).show();
                    return;
                }
                openLocalInbox(account, null);
            })
            .setOnDismissListener(dialog -> { if (dialog == inboxPrompt) inboxPrompt = null; })
            .show();
    }

    private void dismissInboxPrompt() {
        AlertDialog dialog = inboxPrompt;
        inboxPrompt = null;
        if (dialog != null) dialog.dismiss();
    }

    private void openLocalInbox(String account, NativeInboxController.SavedState saved) {
        if (!demo || isDestroyed() || inboxView != null) return;
        pendingInbox = null;
        hideAuthKeyboard();
        LinearLayout root = demoPage();
        inboxAccount = account;
        String path = new java.io.File(getFilesDir(), "inbox.sqlite").getAbsolutePath();
        NativeInboxController controller = new NativeInboxController(path, account, null);
        if (!controller.restoreState(saved)) controller.start();
        inboxView = new NativeInboxView(this, root, controller,
                getResources().getDisplayMetrics().density, this::showChats);
    }

    private void closeLocalInbox() {
        dismissInboxPrompt();
        pendingInbox = null;
        inboxAccount = null;
        if (inboxView != null) {
            hideAuthKeyboard();
            inboxView.dispose();
            inboxView = null;
        }
    }

    private JSONObject thread(long id) {
        JSONArray threads = state.optJSONArray("threads");
        if (threads != null) for (int i=0;i<threads.length();i++) { JSONObject item=threads.optJSONObject(i); if(item!=null && item.optLong("id")==id)return item; }
        return null;
    }
    private void renderChatRows() {
        if(chatRows==null || chatAdapter==null)return;
        final ListView list=chatRows;
        final NativeChatAdapters.Chats adapter=chatAdapter;
        String page=renderedChatQuery+":"+visibleIds.optLong(0)+":"+state.optString("threads_cursor","");
        chatViewport.update(listRows(list,adapter,chatAnchorId,chatAnchorTop),page,false,()->adapter.submit(state,visibleIds));
    }
    private ListView recycledList(){
        ListView list=new ListView(this);list.setDivider(null);list.setDividerHeight(0);
        list.setCacheColorHint(Color.TRANSPARENT);list.setItemsCanFocus(true);
        return list;
    }
    private NativeChatAdapters.Style listStyle(){
        return new NativeChatAdapters.Style(){
            public int dp(float value){return MainActivity.this.dp(value);}
            public TextView text(String value,float size,int color,boolean bold){return MainActivity.this.text(value,size,color,bold);}
            public android.graphics.drawable.Drawable rounded(int color,int stroke,int radius){return MainActivity.this.rounded(color,stroke,radius);}
        };
    }
    private NativeListViewport.Rows listRows(final ListView list,final android.widget.BaseAdapter adapter,final long fallbackId,final int fallbackTop){
        return new NativeListViewport.Rows(){
            public long firstVisibleId(){if(list.getChildAt(0)==null)return fallbackId;int position=list.getFirstVisiblePosition();return position>=0 && position<adapter.getCount()?adapter.getItemId(position):fallbackId;}
            public int firstVisibleTop(){View first=list.getChildAt(0);return first==null?fallbackTop:first.getTop()-list.getPaddingTop();}
            public int positionOfId(long id){for(int i=0;i<adapter.getCount();i++)if(adapter.getItemId(i)==id)return i;return -1;}
            public void post(Runnable action){list.post(action);}
            public void select(int position,int top){list.setSelectionFromTop(position,top);}
            public void end(){list.setSelection(Math.max(0,adapter.getCount()-1));}
        };
    }
    private void applyDemoInsets(LinearLayout root) {
        final int baseLeft=root.getPaddingLeft(),baseTop=root.getPaddingTop(),baseRight=root.getPaddingRight(),baseBottom=root.getPaddingBottom();
        root.setOnApplyWindowInsetsListener((view,insets)->{
            int imeBottom=android.os.Build.VERSION.SDK_INT>=30
                ?insets.getInsets(android.view.WindowInsets.Type.ime()).bottom:0;
            int left=NativeThreadViewportPolicy.safeInset(baseLeft,insets.getSystemWindowInsetLeft(),insets.getStableInsetLeft());
            int top=NativeThreadViewportPolicy.safeInset(baseTop,insets.getSystemWindowInsetTop(),insets.getStableInsetTop());
            int right=NativeThreadViewportPolicy.safeInset(baseRight,insets.getSystemWindowInsetRight(),insets.getStableInsetRight());
            int bottom=NativeThreadViewportPolicy.bottomInset(baseBottom,insets.getSystemWindowInsetBottom(),insets.getStableInsetBottom(),imeBottom);
            view.setPadding(left,top,right,bottom);
            return insets;
        });
    }

    private void showThread(long id) {
        JSONObject thread=thread(id);
        if(thread==null) { showChats(); return; }
        if (liveThread == id && liveSend != null) {
            renderThreadMessages(id, thread);
            return;
        }
        LinearLayout root=demoPage();
        LinearLayout header=new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(dp(10),dp(8),dp(16),dp(8));
        TextView back=text("‹",90,BLUE,false);
        back.setGravity(Gravity.CENTER);
        back.setFocusable(true);
        buttonSemantics(back,"Back to chats");
        back.setOnClickListener(v -> backToChats());
        header.addView(back,new LinearLayout.LayoutParams(dp(48),dp(50)));
        TextView title=text(thread.optString("title"),48,INK,true);
        header.addView(title,new LinearLayout.LayoutParams(0,-2,1));
        root.addView(header);
        banner(root);
        threadMessages=recycledList();
        threadMessages.setPadding(dp(12),dp(12),dp(12),dp(12));
        threadMessages.setClipToPadding(false);
        threadMessages.setContentDescription("Local message list");
        threadMessages.setOnTouchListener((view,event)->{if(event.getActionMasked()==android.view.MotionEvent.ACTION_DOWN)messageViewport.cancel();return false;});
        messageAdapter=new NativeChatAdapters.Messages(this,listStyle(),new NativeChatAdapters.MessageActions(){
            public void reaction(long thread,long message){String[] emojis={"❤","👍","😂","😮","😢","😡"};new AlertDialog.Builder(MainActivity.this).setTitle("Local reaction").setItems(emojis,(dialog,which)->dispatch(CoreCommand.reaction(thread,message,emojis[which]),()->showThread(thread))).show();}
            public void older(long thread,String cursor){dispatch(CoreCommand.messagesPage(thread,cursor),()->showThread(thread));}
            public void latest(long thread){dispatch(CoreCommand.search(searchQuery),()->showThread(thread));}
        });
        threadMessages.setAdapter(messageAdapter);
        root.addView(threadMessages,new LinearLayout.LayoutParams(-1,0,1));
        LinearLayout compose=new LinearLayout(this);
        compose.setPadding(dp(12),dp(8),dp(12),dp(12));
        compose.setGravity(Gravity.CENTER_VERTICAL);
        EditText input=new EditText(this);
        input.setHint("Message (local only)");
        input.setContentDescription("Message (local only)");
        input.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_CAP_SENTENCES|InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        input.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEND|android.view.inputmethod.EditorInfo.IME_FLAG_NO_ENTER_ACTION);
        input.setMaxLines(4);
        input.setTextSize(16);
        input.setPadding(dp(14),dp(10),dp(14),dp(10));
        input.setBackground(rounded(Color.rgb(242,243,245),0,dp(24)));
        input.setText(core.stagedDraft(id,thread.optString("draft")));
        compose.addView(input,new LinearLayout.LayoutParams(0,-2,1));
        TextView send=text("Send",40,BLUE,true);
        send.setGravity(Gravity.CENTER);
        send.setContentDescription("Send local message");
        final NativeSendCallbacks callbacks = new NativeSendCallbacks(new NativeSendCallbacks.Editor() {
            public String text() { return input.getText().toString(); }
            public void clear() { input.getText().clear(); }
            public void sendEnabled(boolean enabled) { send.setEnabled(enabled); send.setAlpha(enabled ? 1f : .45f); }
        }, (value, acknowledgement) -> {
            final long screen = uiRequests.current();
            core.submit(CoreCommand.send(id,value,System.currentTimeMillis()), (result,failure) -> {
                // Transaction acceptance must settle even when its screen render became obsolete.
                if (failure instanceof OrderedCoreCoordinator.CommandCancelled) {
                    acknowledgement.cancel();
                    return;
                }
                acknowledgement.complete(failure == null);
                if (!uiRequests.accepts(screen) || isDestroyed()) return;
                if (failure != null) { showCoreFailure(failure); return; }
                if (result != null) { state=result.state.state; visibleIds=result.state.visible; }
                if (liveThread == id) showThread(id);
            });
        });
        liveThread = id;
        liveSend = callbacks;
        input.addTextChangedListener(watcher(() -> {
            callbacks.changed();
            core.stageDraft(id,input.getText().toString(),draftFailure());
        }));
        input.setOnEditorActionListener((view,actionId,event)->{
            if(actionId!=android.view.inputmethod.EditorInfo.IME_ACTION_SEND)return false;
            callbacks.send();
            return true;
        });
        send.setFocusable(true);
        buttonSemantics(send,"Send local message");
        send.setOnClickListener(v -> callbacks.send());
        compose.addView(send,new LinearLayout.LayoutParams(dp(64),dp(48)));
        root.addView(compose);
        renderThreadMessages(id, thread);
    }
    private void renderThreadMessages(long id, JSONObject thread) {
        if(threadMessages==null || messageAdapter==null)return;
        final ListView list=threadMessages;
        final NativeChatAdapters.Messages adapter=messageAdapter;
        final JSONArray items=thread.optJSONArray("messages");
        long first=items==null || items.length()==0?0:items.optJSONObject(0).optLong("id");
        long last=items==null || items.length()==0?0:items.optJSONObject(items.length()-1).optLong("id");
        String cursor=state.optString("messages_cursor","");
        boolean paged=state.optBoolean("messages_paged");
        boolean followEnd=renderedMessageLast==0 || (last!=renderedMessageLast && !paged);
        // The first ID identifies a page; reactions/draft acknowledgements keep it.
        String page=id+":"+first+":"+paged;
        messageViewport.update(listRows(list,adapter,0,0),page,followEnd,()->adapter.submit(id,items,cursor,paged));
        renderedMessageLast=last;
    }
    private void backToChats() { dispatch(CoreCommand.close(), this::showChats); }
    @Override public void onBackPressed() {
        if (inboxView != null) {
            inboxView.back();
            return;
        }
        if (pendingInbox != null) {
            pendingInbox = null;
            return;
        }
        if(demo && state!=null && !state.isNull("selected_thread")){backToChats();return;}
        if(demo){core.flush(null);showLogin();return;}
        super.onBackPressed();
    }

    private void buttonSemantics(View view, String label) {
        view.setContentDescription(label);
        view.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override public void onInitializeAccessibilityNodeInfo(View host, android.view.accessibility.AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(host, info);
                info.setClassName(android.widget.Button.class.getName());
            }
        });
    }
}
