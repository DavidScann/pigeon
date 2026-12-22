package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.ColorDrawable;
import android.os.Bundle;
import android.text.Editable;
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
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Android Views shell. The local demo is a projection of the shared Rust ChatStore. */
public final class MainActivity extends Activity {
    private static final int BLUE = Color.rgb(8, 102, 255);
    private static final int INK = Color.rgb(17, 17, 17);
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
    private boolean languageOpen;
    private String authRoute = "login";
    private Dialog registrationCancel;
    // Selection survives recreation; identifiers and passwords are never saved.
    private static boolean recoveryEmailMode;
    private boolean recoveryFromRegistration;
    private String searchQuery = "";
    private FrameLayout loginRoot;
    private ScrollView loginScroller;
    private FrameLayout languageOverlay;
    private EditText identifier;
    private EditText password;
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
    private final String[] languages = {"English (US)", "Tiếng Việt", "Español", "Français (France)", "中文(简体)", "العربية", "한국어", "Português (Brasil)", "Italiano", "日本語"};

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        getWindow().setStatusBarColor(Color.WHITE);
        getWindow().setNavigationBarColor(Color.WHITE);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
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
        if (saved == null || !saved.containsKey("native.navigation.route")) {
            if (demo) enterDemo(); else showLogin();
            return;
        }
        NativeNavigationState navigation = NativeNavigationState.restore(
            saved.getString("native.navigation.route"), saved.getBoolean("native.navigation.demo", false),
            saved.getBoolean("native.navigation.recovery_email", false),
            saved.getBoolean("native.navigation.recovery_from_registration", false));
        recoveryEmailMode = navigation.recoveryEmailMode;
        recoveryFromRegistration = navigation.recoveryFromRegistration;
        demo = navigation.demo;
        Object retained = getLastNonConfigurationInstance();
        if (demo && saved.getBoolean("native.navigation.local_inbox", false)
                && retained instanceof RetainedInboxState) {
            pendingInbox = (RetainedInboxState) retained;
        }
        if (demo) enterDemo();
        else if (NativeNavigationState.RECOVERY.equals(navigation.route)) renderRecovery();
        else if (NativeNavigationState.REGISTRATION.equals(navigation.route)) showRegistration();
        else if (NativeNavigationState.NAME.equals(navigation.route)) showNameEntry();
        else showLogin();
    }

    @Override protected void onSaveInstanceState(Bundle saved) {
        super.onSaveInstanceState(saved);
        NativeNavigationState navigation = NativeNavigationState.restore(
            authRoute, demo, recoveryEmailMode, recoveryFromRegistration);
        saved.putString("native.navigation.route", navigation.route);
        saved.putBoolean("native.navigation.demo", navigation.demo);
        saved.putBoolean("native.navigation.recovery_email", navigation.recoveryEmailMode);
        saved.putBoolean("native.navigation.recovery_from_registration", navigation.recoveryFromRegistration);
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
    private TextView loginButton(String label, boolean filled) {
        TextView button = text(label, 40, filled ? Color.WHITE : Color.rgb(0, 100, 224), false);
        button.setGravity(Gravity.CENTER);
        if (!filled) button.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        button.setPadding(0, px(filled ? 2 : 4), filled ? 0 : px(4), 0);
        button.setBackground(rounded(filled ? Color.rgb(0, 100, 224) : Color.WHITE, filled ? 0 : Color.rgb(0, 100, 224), px(58)));
        button.setContentDescription(label);
        return button;
    }
    private EditText loginField(String hint, boolean secure) {
        EditText field = new EditText(this);
        field.setSingleLine(true);
        field.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(39));
        field.setLetterSpacing(0.007f);
        field.setTextColor(INK);
        field.setHintTextColor(Color.rgb(104, 106, 110));
        field.setHint(hint);
        field.setContentDescription(hint);
        field.setPadding(px(42), 0, px(42), 0);
        field.setInputType(secure ? InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD : InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS);
        // Android selects a monospace font for password input. The two empty hints use the same face.
        field.setTypeface(Typeface.create("sans-serif", Typeface.NORMAL));
        field.setSaveEnabled(false);
        field.setBackground(rounded(Color.WHITE, Color.rgb(224, 226, 228), px(42)));
        field.setOnFocusChangeListener((v, focused) -> field.setBackground(rounded(Color.WHITE, focused ? Color.rgb(113, 117, 121) : Color.rgb(224, 226, 228), px(42))));
        return field;
    }

    private void showLogin() {
        closeLocalInbox();
        detachLogin();
        uiRequests.next();
        detachComposer();
        demo = false;
        languageOpen = false;
        authRoute = "login";
        hideAuthKeyboard();
        preferences.edit().putBoolean("local_demo", false).apply();
        loginScroller = new ScrollView(this);
        configureResponsiveScroller(loginScroller);
        loginRoot = new FrameLayout(this);
        loginRoot.setBackgroundColor(Color.WHITE);
        loginRoot.setFocusableInTouchMode(true);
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
    private void buildLogin() {
        loginRoot.removeAllViews();
        float fullHeight = NativeAuthLayoutPolicy.loginCanvasHeight(viewportHeight, Math.round(1080 * scale));
        loginRoot.setMinimumHeight(px(fullHeight));
        FrameLayout language = new FrameLayout(this);
        language.setContentDescription("Select language, English (US)");
        language.setOnClickListener(v -> showLanguages());
        TextView languageName = text("English (US)", 36, Color.rgb(104, 106, 110), false);
        languageName.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
        place(language, languageName, 45, -7, 210, 64);
        View languageChevron = new View(this) {
            private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
            @Override protected void onDraw(Canvas canvas) {
                stroke.setColor(Color.rgb(104, 106, 110));
                stroke.setStyle(Paint.Style.STROKE);
                stroke.setStrokeWidth(getWidth() * 5f / 32f);
                stroke.setStrokeCap(Paint.Cap.ROUND);
                stroke.setStrokeJoin(Paint.Join.ROUND);
                Path path = new Path();
                path.moveTo(getWidth() * 2.5f / 32f, getHeight() * 2.5f / 20f);
                path.lineTo(getWidth() * 16f / 32f, getHeight() * 17.5f / 20f);
                path.lineTo(getWidth() * 29.5f / 32f, getHeight() * 2.5f / 20f);
                canvas.drawPath(path, stroke);
            }
        };
        place(language, languageChevron, 254, 18, 32, 20);
        place(loginRoot, language, 374, 277, 332, 57);
        BrandView logo = new BrandView(this, false);
        logo.setContentDescription("Messenger from Meta logo. Long press for local offline demo.");
        logo.setOnLongClickListener(v -> { new AlertDialog.Builder(this).setTitle("Local offline demo").setMessage("Open sample chats backed by Rust on this device. This does not sign in and cannot send messages to Messenger.").setNegativeButton("Cancel", null).setPositiveButton("Open local demo", (dialog, which) -> enterDemo()).show(); return true; });
        place(loginRoot, logo, 459, 565, 162, 161);
        identifier = loginField("Mobile number or email", false);
        password = loginField("Password", true);
        place(loginRoot, identifier, 42, 1006, 996, 157);
        place(loginRoot, password, 42, 1195, 996, 157);
        loginSubmit = loginButton("Log in", true);
        loginSubmit.setOnClickListener(v -> submitLogin());
        place(loginRoot, loginSubmit, 42, 1384, 996, 116);
        attachLogin();
        TextView forgot = text("Forgot password?", 40, Color.rgb(17, 17, 18), false);
        forgot.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        forgot.setPadding(0, 0, px(2), px(2));
        forgot.setGravity(Gravity.CENTER);
        forgot.setOnClickListener(v -> showRecovery());
        place(loginRoot, forgot, 336, 1532, 408, 95);
        TextView create = loginButton("Create new account", false);
        create.setOnClickListener(v -> showRegistration());
        place(loginRoot, create, 42, NativeAuthLayoutPolicy.loginCreateTop(fullHeight), 996, 116);
        BrandView meta = new BrandView(this, true);
        meta.setContentDescription("Meta logo");
        place(loginRoot, meta, 460, NativeAuthLayoutPolicy.loginFooterTop(fullHeight) + 2, 163, 43);
        if (largeAuthText()) {
            prepareLargeAuthText(loginRoot);
            reflowLargeLoginPage();
        }
        loginRoot.requestFocus();
    }
    /** Personal chats use Meta's web session; the password is typed on Meta's page, never here. */
    private void submitLogin() {
        if(loginAttachment==0 || demo || !"login".equals(authRoute))return;
        if(password!=null)password.getText().clear();
        hideAuthKeyboard();
        // The status screen signs in first when no session is saved, then connects read-only.
        startActivity(new android.content.Intent(this, WebSessionStatusActivity.class));
    }
    private void attachLogin(){
        if(loginCoordinator==null || loginSubmit==null || loginAttachment!=0 || !loginResumed || demo || !"login".equals(authRoute))return;
        loginAttachment=loginCoordinator.attach((busy,result)->{
            if(isDestroyed() || demo || !"login".equals(authRoute))return;
            loginSubmit.setEnabled(!busy);loginSubmit.setAlpha(busy?.55f:1f);
            loginSubmit.setText(busy?"Signing in…":"Log in");
            loginSubmit.setContentDescription(busy?"Signing in":"Log in");
            if (largeAuthText() && loginRoot != null) loginRoot.post(this::reflowLargeLoginPage);
            identifier.setEnabled(!busy);password.setEnabled(!busy);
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
        if(password!=null)password.getText().clear();
    }
    private void hideAuthKeyboard() {
        View focus = getCurrentFocus();
        if (focus != null) ((InputMethodManager)getSystemService(INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(focus.getWindowToken(), 0);
    }
    private FrameLayout authPage(String route) {
        detachLogin();
        hideAuthKeyboard();
        uiRequests.next();
        detachComposer();
        demo = false;
        languageOpen = false;
        authRoute = route;
        int contentWidth = authContentWidth();
        scale = contentWidth / 1080f;
        ScrollView scroller = new ScrollView(this);
        configureResponsiveScroller(scroller);
        scroller.addOnLayoutChangeListener((view, l, t, r, b, oldL, oldT, oldR, oldB) -> {
            if (r - l != oldR - oldL) resizeRegistrationCancel(registrationCancel);
        });
        FrameLayout page = new FrameLayout(this);
        page.setBackgroundColor(Color.WHITE);
        page.setFocusableInTouchMode(true);
        page.setMinimumHeight(px(2400));
        scroller.addView(page, authCanvasParams(contentWidth));
        setContentView(scroller);
        return page;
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
    /** These auth field containers have a label, an input, then an optional trailing icon. */
    private void reflowLargeAuthField(FrameLayout field) {
        int width = ((FrameLayout.LayoutParams) field.getLayoutParams()).width;
        TextView label = (TextView) field.getChildAt(0);
        EditText input = (EditText) field.getChildAt(1);
        int textWidth = width - px(field.getChildCount() > 2 ? 179 : 84);
        FrameLayout.LayoutParams labelParams = (FrameLayout.LayoutParams) label.getLayoutParams();
        labelParams.leftMargin = px(42);
        labelParams.topMargin = px(26);
        labelParams.width = textWidth;
        labelParams.height = measureAuthHeight(label, textWidth, px(47));
        label.setLayoutParams(labelParams);
        FrameLayout.LayoutParams inputParams = (FrameLayout.LayoutParams) input.getLayoutParams();
        inputParams.leftMargin = px(42);
        inputParams.topMargin = labelParams.topMargin + labelParams.height + px(6);
        inputParams.width = textWidth;
        inputParams.height = measureAuthHeight(input, textWidth, px(52));
        input.setLayoutParams(inputParams);
        int height = Math.max(px(157), inputParams.topMargin + inputParams.height + px(32));
        FrameLayout.LayoutParams fieldParams = (FrameLayout.LayoutParams) field.getLayoutParams();
        fieldParams.height = height;
        field.setLayoutParams(fieldParams);
        field.setMinimumHeight(height);
        for (int i = 2; i < field.getChildCount(); i++) {
            View icon = field.getChildAt(i);
            FrameLayout.LayoutParams iconParams = (FrameLayout.LayoutParams) icon.getLayoutParams();
            iconParams.leftMargin = width - px(42) - iconParams.width;
            iconParams.topMargin = (height - iconParams.height) / 2;
            icon.setLayoutParams(iconParams);
        }
    }
    private void reflowLargeLoginPage() {
        if (loginRoot == null || !"login".equals(authRoute) || loginRoot.getChildCount() != 8) return;
        FrameLayout language = (FrameLayout) loginRoot.getChildAt(0);
        TextView label = (TextView) language.getChildAt(0);
        View chevron = language.getChildAt(1);
        label.measure(View.MeasureSpec.makeMeasureSpec(px(870), View.MeasureSpec.AT_MOST),
            View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        FrameLayout.LayoutParams labelParams = (FrameLayout.LayoutParams) label.getLayoutParams();
        labelParams.width = label.getMeasuredWidth();
        labelParams.height = Math.max(px(64), label.getMeasuredHeight());
        labelParams.leftMargin = 0;
        labelParams.topMargin = 0;
        label.setLayoutParams(labelParams);
        FrameLayout.LayoutParams chevronParams = (FrameLayout.LayoutParams) chevron.getLayoutParams();
        chevronParams.leftMargin = labelParams.width + px(20);
        chevronParams.topMargin = (labelParams.height - chevronParams.height) / 2;
        chevron.setLayoutParams(chevronParams);
        FrameLayout.LayoutParams languageParams = (FrameLayout.LayoutParams) language.getLayoutParams();
        languageParams.width = chevronParams.leftMargin + chevronParams.width;
        languageParams.height = labelParams.height;
        languageParams.leftMargin = (px(1080) - languageParams.width) / 2;
        language.setLayoutParams(languageParams);
        View[] rows = new View[8];
        for (int i = 0; i < rows.length; i++) rows[i] = loginRoot.getChildAt(i);
        float fullHeight = NativeAuthLayoutPolicy.loginCanvasHeight(viewportHeight, Math.round(1080 * scale));
        flowLargeAuthRows(loginRoot, rows,
            new float[]{277, 565, 1006, 1195, 1384, 1532, NativeAuthLayoutPolicy.loginCreateTop(fullHeight),
                    NativeAuthLayoutPolicy.loginFooterTop(fullHeight)},
            new float[]{57, 161, 157, 157, 116, 95, 116, 45},
            new float[]{0, 100, 100, 32, 32, 32, 68, 47});
    }
    private void reflowLargeNamePage(FrameLayout page, View[] rows) {
        for (int i = 2; i <= 3; i++) {
            FrameLayout field = (FrameLayout) rows[i];
            FrameLayout.LayoutParams params = (FrameLayout.LayoutParams) field.getLayoutParams();
            params.leftMargin = px(42);
            params.width = px(996);
            field.setLayoutParams(params);
            reflowLargeAuthField(field);
        }
        boolean errorVisible = rows[4].getVisibility() != View.GONE;
        flowLargeAuthRows(page, rows,
            new float[]{265, 356, 474, 474, 644, errorVisible ? 754 : 684, 2158},
            new float[]{91, 97, 157, 157, 57, 116, 95},
            new float[]{0, 0, 21, 31, 13, 53, 68});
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
                // A sibling's padding can change without changing the sheet's measure specs.
                if (view == loginScroller && languageOverlay != null) languageOverlay.requestLayout();
            }
            // Side insets can change without a new layout width.
            resizeRegistrationCancel(registrationCancel);
            return insets;
        });
    }
    private void authBack(FrameLayout page, Runnable action) {
        View back = new View(this) {
            private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
            @Override protected void onDraw(Canvas canvas) {
                canvas.save();
                canvas.scale(getWidth() / 63f, getHeight() / 116f);
                stroke.setColor(INK);
                stroke.setStyle(Paint.Style.STROKE);
                stroke.setStrokeWidth(5);
                stroke.setStrokeCap(Paint.Cap.ROUND);
                stroke.setStrokeJoin(Paint.Join.ROUND);
                Path arrow = new Path();
                arrow.moveTo(49, 58); arrow.lineTo(13, 58);
                arrow.moveTo(26, 44); arrow.lineTo(12, 58); arrow.lineTo(26, 72);
                canvas.drawPath(arrow, stroke);
                canvas.restore();
            }
        };
        buttonSemantics(back, "Back");
        back.setOnClickListener(v -> action.run());
        place(page, back, 37, 139, 63, 116);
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
    private TextView authButton(String label, boolean primary) {
        TextView button = text(label, 42, primary ? Color.WHITE : INK, false);
        button.setPadding(0, px(2), 0, 0);
        button.setGravity(Gravity.CENTER);
        button.setBackground(rounded(primary ? Color.rgb(0,100,224) : Color.rgb(242,242,242), 0, px(58)));
        button.setContentDescription(label);
        return button;
    }
    private void showRecovery() { openRecovery(false); }
    private void openRecovery(boolean fromRegistration) {
        recoveryFromRegistration = fromRegistration;
        renderRecovery();
    }
    private void returnFromRecovery() {
        if (NativeNavigationState.REGISTRATION.equals(NativeNavigationState.recoveryBackRoute(recoveryFromRegistration))) showRegistration(); else showLogin();
    }
    private void renderRecovery() {
        final boolean emailMode = recoveryEmailMode;
        FrameLayout page = authPage("recovery");
        authBack(page, this::returnFromRecovery);
        TextView heading = text("Find your account", 65, INK, false);
        heading.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        heading.setAccessibilityHeading(true);
        place(page, heading, 43, 265, 995, 91);
        TextView instruction = text(emailMode ? "Enter your email address." : "Enter your mobile number.", 42, INK, false);
        place(page, instruction, emailMode ? 42 : 43, emailMode ? 350 : 351, emailMode ? 996 : 995, 97);
        FrameLayout field = new FrameLayout(this);
        field.setBackground(rounded(Color.WHITE, Color.rgb(106,109,113), px(42)));
        place(page, field, 42, 474, 996, 157);
        TextView label = text(emailMode ? "Email" : "Mobile number", 36, MUTED, false);
        place(field, label, 42, 28, 817, 47);
        EditText mobile = new EditText(this);
        mobile.setId(View.generateViewId());
        label.setLabelFor(mobile.getId());
        mobile.setSingleLine(true);
        mobile.setInputType(emailMode ? InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS : InputType.TYPE_CLASS_NUMBER);
        mobile.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
        mobile.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(40));
        mobile.setTextColor(INK);
        mobile.setPadding(0,0,0,0);
        mobile.setBackgroundColor(Color.TRANSPARENT);
        mobile.setSaveEnabled(false);
        place(field, mobile, 42, 73, 817, 52);
        if (!emailMode) {
        View clear = new View(this) {
            private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
            @Override protected void onDraw(Canvas canvas) {
                stroke.setColor(MUTED); stroke.setStrokeWidth(px(5)); stroke.setStrokeCap(Paint.Cap.ROUND);
                canvas.drawLine(getWidth()*.22f,getHeight()*.22f,getWidth()*.78f,getHeight()*.78f,stroke);
                canvas.drawLine(getWidth()*.78f,getHeight()*.22f,getWidth()*.22f,getHeight()*.78f,stroke);
            }
        };
        buttonSemantics(clear, "Clear Mobile number text");
        clear.setOnClickListener(v -> mobile.getText().clear());
        place(field, clear, 891, 47, 63, 63);
        }
        field.setOnClickListener(v -> { mobile.requestFocus(); ((InputMethodManager)getSystemService(INPUT_METHOD_SERVICE)).showSoftInput(mobile, InputMethodManager.SHOW_IMPLICIT); });
        TextView next = authButton("Continue", true);
        buttonSemantics(next, "Continue");
        next.setOnClickListener(v -> showOfflineBoundary("Account recovery"));
        place(page, next, 42, 684, 996, 116);
        TextView email = text(emailMode ? "Search by mobile number instead" : "Search by email instead", 40, INK, false);
        email.setGravity(Gravity.CENTER);
        buttonSemantics(email, emailMode ? "Search by mobile number instead" : "Search by email instead");
        email.setOnClickListener(v -> { recoveryEmailMode = !emailMode; renderRecovery(); });
        place(page, email, emailMode ? 201 : 287, 831, emailMode ? 678 : 506, 95);
        if (largeAuthText()) {
            prepareLargeAuthText(page);
            reflowLargeAuthField(field);
            flowLargeAuthRows(page, new View[]{heading, instruction, field, next, email},
                new float[]{265, emailMode ? 350 : 351, 474, 684, 831},
                new float[]{91, 97, 157, 116, 95}, new float[]{0, 0, 27, 53, 31});
        }
        mobile.requestFocus();
        mobile.post(() -> { if ("recovery".equals(authRoute) && mobile.isAttachedToWindow()) ((InputMethodManager)getSystemService(INPUT_METHOD_SERVICE)).showSoftInput(mobile, InputMethodManager.SHOW_IMPLICIT); });
    }
    private void showRegistration() {
        FrameLayout page = authPage("registration");
        authBack(page, this::confirmRegistrationCancel);
        // Only static illustration pixels are runtime-derived; every control and label remains native.
        try (java.io.InputStream stream = getAssets().open("registration-illustration.png")) {
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inScaled = false;
            options.inPreferredConfig = Bitmap.Config.ARGB_8888;
            Bitmap bitmap = BitmapFactory.decodeStream(stream, null, options);
            if (bitmap == null || bitmap.getWidth() != 1080 || bitmap.getHeight() != 809) {
                throw new IllegalStateException("Invalid registration illustration asset");
            }
            bitmap.setDensity(Bitmap.DENSITY_NONE);
            ImageView artwork = new ImageView(this);
            artwork.setScaleType(ImageView.ScaleType.FIT_XY);
            artwork.setImageBitmap(bitmap);
            artwork.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            artwork.setClickable(false);
            artwork.setFocusable(false);
            place(page, artwork, 0, 286, 1080, 809);
        } catch (java.io.IOException error) {
            throw new IllegalStateException("Required registration illustration asset is missing", error);
        }
        TextView heading = text("Get started on Messenger with a Meta Account", 65, INK, false);
        heading.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        heading.setLineSpacing(px(6), 1f);
        heading.setPadding(0,px(6),0,0);
        heading.setAccessibilityHeading(true);
        place(page, heading, 42, 1095, 996, 231);
        TextView body = text("A Meta Account lets you access Meta apps and devices, like Facebook and Messenger, easily and securely.", 41, INK, false);
        body.setLineSpacing(px(2), 1f);
        body.setGravity(Gravity.TOP);
        place(page, body, 43, 1336, 995, 187);
        TextView shared = text("Signing up for Messenger will sign you up for Facebook, too.", 41, INK, false);
        shared.setLineSpacing(px(2), 1f);
        shared.setGravity(Gravity.TOP);
        place(page, shared, 42, 1537, 996, 135);
        TextView start = authButton("Get started", true);
        start.setOnClickListener(v -> {
            showNameEntry();
            // Android owns this gate; dismissing it leaves the untouched name form underneath.
            requestPermissions(new String[]{android.Manifest.permission.READ_CONTACTS}, 24);
        });
        TextView find = authButton("Find my account", false);
        find.setOnClickListener(v -> openRecovery(true));
        place(page, start, 42, 2031, 996, 116);
        place(page, find, 42, 2179, 996, 116);
        if (largeAuthText()) {
            prepareLargeAuthText(page);
            flowLargeAuthRows(page, new View[]{heading, body, shared, start, find},
                new float[]{1095, 1336, 1537, 2031, 2179},
                new float[]{231, 187, 135, 116, 116}, new float[]{0, 10, 14, 68, 32});
        }
        page.requestFocus();
    }
    private void showNameEntry() {
        FrameLayout page = authPage("name");
        authBack(page, this::showRegistration);

        TextView heading = text("What's your name?", 65, INK, false);
        heading.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        heading.setAccessibilityHeading(true);
        place(page, heading, 42, 265, 996, 91);
        TextView description = text("Enter the name you use in real life.", 42, INK, false);
        // Align the observed name-description baseline without moving its accessible bounds.
        description.setPadding(0, 0, 0, px(10));
        place(page, description, 42, 356, 996, 97);

        FrameLayout firstContainer = new FrameLayout(this);
        firstContainer.setBackground(rounded(Color.WHITE, Color.rgb(106, 109, 113), px(42)));
        place(page, firstContainer, 42, 474, 482, 157);
        TextView firstLabel = text("First name", 36, MUTED, false);
        firstLabel.setId(View.generateViewId());
        place(firstContainer, firstLabel, 42, 26, 398, 47);
        EditText firstName = new EditText(this);
        firstName.setSingleLine(true);
        firstName.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(40));
        firstName.setTextColor(INK);
        firstName.setHintTextColor(MUTED);
        firstName.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_WORDS | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        firstName.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_NEXT);
        firstName.setPadding(0, 0, 0, 0);
        firstName.setBackgroundColor(Color.TRANSPARENT);
        firstName.setSaveEnabled(false);
        firstName.setId(View.generateViewId());
        firstLabel.setLabelFor(firstName.getId());
        place(firstContainer, firstName, 42, 73, 303, 52);

        FrameLayout lastContainer = new FrameLayout(this);
        lastContainer.setBackground(rounded(Color.WHITE, Color.rgb(224, 226, 229), px(42)));
        place(page, lastContainer, 556, 474, 482, 157);
        TextView lastLabel = text("Last name", 36, MUTED, false);
        lastLabel.setId(View.generateViewId());
        place(lastContainer, lastLabel, 42, 54, 398, 50);
        EditText lastName = new EditText(this);
        lastName.setSingleLine(true);
        lastName.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(40));
        lastName.setTextColor(INK);
        lastName.setHintTextColor(MUTED);
        lastName.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_WORDS | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        lastName.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
        lastName.setPadding(0, 0, 0, 0);
        lastName.setBackgroundColor(Color.TRANSPARENT);
        lastName.setSaveEnabled(false);
        lastName.setId(View.generateViewId());
        lastLabel.setLabelFor(lastName.getId());
        place(lastContainer, lastName, 42, 73, 303, 52);

        TextView next = authButton("Next", true);
        buttonSemantics(next, "Next");
        place(page, next, 42, 684, 996, 116);
        final int invalidColor = Color.rgb(211, 17, 48);
        final String requiredNames = "Please enter your first and last name.";
        TextView nameError = text(requiredNames, 36, invalidColor, false);
        // Match the observed glyph baseline while retaining the original view bounds.
        nameError.setPadding(0, px(14), 0, 0);
        nameError.setVisibility(View.GONE);
        nameError.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        place(page, nameError, 42, 644, 996, 57);
        ImageView[] invalidIcons = new ImageView[2];
        FrameLayout[] containers = {firstContainer, lastContainer};
        String[] fieldNames = {"First name", "Last name"};
        for (int i = 0; i < invalidIcons.length; i++) {
            ImageView icon = new ImageView(this) {
                private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
                @Override protected void onDraw(Canvas canvas) {
                    paint.setColor(invalidColor);
                    paint.setStyle(Paint.Style.STROKE);
                    paint.setStrokeWidth(px(5));
                    canvas.drawCircle(getWidth() / 2f, getHeight() / 2f, px(24), paint);
                    paint.setStrokeCap(Paint.Cap.ROUND);
                    canvas.drawLine(getWidth() / 2f, px(20), getWidth() / 2f, px(33), paint);
                    paint.setStyle(Paint.Style.FILL);
                    canvas.drawCircle(getWidth() / 2f, px(42), px(3), paint);
                }
            };
            icon.setContentDescription("Input " + fieldNames[i] + " is invalid.");
            icon.setEnabled(false);
            icon.setVisibility(View.GONE);
            place(containers[i], icon, 377, 47, 63, 63);
            invalidIcons[i] = icon;
        }
        final Runnable[] reflowNames = {() -> {}};
        next.setOnClickListener(v -> {
            // Only the observed both-empty submission is defined in this slice.
            if (firstName.length() != 0 || lastName.length() != 0) return;
            firstContainer.setBackground(rounded(Color.WHITE, invalidColor, px(42)));
            lastContainer.setBackground(rounded(Color.WHITE, invalidColor, px(42)));
            firstLabel.setTextColor(invalidColor);
            lastLabel.setTextColor(invalidColor);
            firstLabel.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(40));
            lastLabel.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(40));
            if (largeAuthText()) {
                scaleAuthText(firstLabel);
                scaleAuthText(lastLabel);
            }
            FrameLayout.LayoutParams firstLabelParams = (FrameLayout.LayoutParams) firstLabel.getLayoutParams();
            firstLabelParams.topMargin = px(54);
            firstLabelParams.height = px(50);
            firstLabel.setLayoutParams(firstLabelParams);
            for (ImageView icon : invalidIcons) icon.setVisibility(View.VISIBLE);
            for (EditText field : new EditText[]{firstName, lastName}) {
                field.setCursorVisible(false);
                field.setAccessibilityDelegate(new View.AccessibilityDelegate() {
                    @Override public void onInitializeAccessibilityNodeInfo(View host, android.view.accessibility.AccessibilityNodeInfo info) {
                        super.onInitializeAccessibilityNodeInfo(host, info);
                        info.setContentInvalid(true);
                        info.setError(requiredNames);
                    }
                });
            }
            nameError.setVisibility(View.VISIBLE);
            FrameLayout.LayoutParams nextParams = (FrameLayout.LayoutParams) next.getLayoutParams();
            nextParams.topMargin = px(754);
            next.setLayoutParams(nextParams);
            reflowNames[0].run();
            ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(firstName.getWindowToken(), 0);
        });
        TextView find = text("Find my account", 40, Color.rgb(0, 100, 224), false);
        find.setGravity(Gravity.CENTER);
        buttonSemantics(find, "Find my account");
        find.setOnClickListener(v -> openRecovery(true));
        place(page, find, 349, 2158, 382, 95);

        View[] nameRows = {heading, description, firstContainer, lastContainer, nameError, next, find};
        if (largeAuthText()) {
            prepareLargeAuthText(page);
            reflowNames[0] = () -> reflowLargeNamePage(page, nameRows);
            reflowNames[0].run();
        }
        firstName.requestFocus();
        firstName.post(() -> {
            if ("name".equals(authRoute) && firstName.isAttachedToWindow()) {
                ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(firstName.getWindowToken(), 0);
            }
        });
    }
    private TextView overlayText(String value, float size, int color, boolean bold) {
        TextView label = text(value, size, color, bold);
        if (largeAuthText()) scaleAuthText(label);
        return label;
    }
    private void resizeRegistrationCancel(Dialog dialog) {
        if (dialog == null || dialog != registrationCancel || !dialog.isShowing()) return;
        android.view.Window window = dialog.getWindow();
        if (window == null) return;
        int width = NativeAuthLayoutPolicy.cancelDialogWidth(authContentWidth());
        android.view.WindowManager.LayoutParams params = window.getAttributes();
        if (params.width != width || params.height != ViewGroup.LayoutParams.WRAP_CONTENT) {
            window.setLayout(width, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
    }
    private void addCancelRow(LinearLayout content, TextView row, int gap, int height) {
        row.setMinHeight(px(height));
        if (row.isClickable() && largeAuthText()) {
            row.setMinHeight(Math.max(px(height), dp(48)));
            row.setPadding(0, dp(8), 0, dp(8));
        }
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = px(gap);
        content.addView(row, params);
    }
    private void confirmRegistrationCancel() {
        if (registrationCancel != null && registrationCancel.isShowing()) return;
        Dialog dialog = new Dialog(this);
        registrationCancel = dialog;
        dialog.requestWindowFeature(android.view.Window.FEATURE_NO_TITLE);
        ScrollView scroll = new ScrollView(this);
        scroll.setBackground(rounded(Color.WHITE,0,px(4)));
        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(px(63), 0, px(63), px(11));
        scroll.addView(content, new ScrollView.LayoutParams(-1, -2));
        TextView title = overlayText("Do you want to stop creating your account?",47,INK,false);
        title.setTypeface(Typeface.create("sans-serif-medium",Typeface.NORMAL));
        addCancelRow(content, title, 50, 117);
        TextView body = overlayText("If you stop now, you’ll lose any progress you’ve made.",42,Color.rgb(33,33,33),false);
        addCancelRow(content, body, 21, 106);
        TextView stop = overlayText("STOP CREATING ACCOUNT",36,Color.rgb(0,100,224),false);
        stop.setTypeface(Typeface.create("sans-serif-medium",Typeface.NORMAL));
        stop.setGravity(Gravity.RIGHT|Gravity.CENTER_VERTICAL);
        stop.setOnClickListener(v -> { dialog.dismiss(); showLogin(); });
        addCancelRow(content, stop, 29, 142);
        TextView keep = overlayText("CONTINUE CREATING ACCOUNT",36,INK,false);
        keep.setTypeface(Typeface.create("sans-serif-medium",Typeface.NORMAL));
        keep.setGravity(Gravity.RIGHT|Gravity.CENTER_VERTICAL);
        keep.setOnClickListener(v -> dialog.dismiss());
        addCancelRow(content, keep, 0, 142);
        dialog.setContentView(scroll);
        dialog.setOnDismissListener(ignored -> {
            if (registrationCancel == dialog) registrationCancel = null;
        });
        dialog.show();
        android.view.Window window = dialog.getWindow();
        window.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        window.setDimAmount(.6f);
        resizeRegistrationCancel(dialog);
    }
    private void showOfflineBoundary(String operation) {
        new AlertDialog.Builder(this).setTitle(operation + " unavailable")
            .setMessage("This offline build cannot connect to Messenger. Nothing has been submitted.")
            .setPositiveButton("Close", null).show();
    }
    private void showUnavailable(String operation) {
        new AlertDialog.Builder(this).setTitle(operation + " unavailable").setMessage("This native reconstruction has no authentication or network transport. Do not enter real credentials. Sample chats are available by long pressing the Messenger logo.").setPositiveButton("Close", null).show();
    }
    private void showLanguages() {
        if (languageOpen) return;
        languageOpen = true;
        hideAuthKeyboard();
        ScrollView login = loginScroller;
        int accessibility = login.getImportantForAccessibility();
        int focusability = login.getDescendantFocusability();
        View previousFocus = login.findFocus();
        FrameLayout sheet = new FrameLayout(this);
        sheet.setBackground(rounded(Color.WHITE, 0, px(64)));
        sheet.setOnClickListener(v -> {});
        FrameLayout header = new FrameLayout(this);
        TextView title = overlayText("Select your language", 62, INK, true);
        int closeSize = largeAuthText() ? Math.max(dp(48), px(92)) : px(92);
        int titleTop = px(64) + closeSize + px(27);
        View handle = new View(this);
        handle.setBackground(rounded(Color.rgb(134, 138, 141), 0, px(5)));
        FrameLayout.LayoutParams handleParams = new FrameLayout.LayoutParams(px(96), px(12), Gravity.CENTER_HORIZONTAL);
        handleParams.topMargin = px(15);
        header.addView(handle, handleParams);
        TextView close = text("×", 80, INK, false);
        close.setGravity(Gravity.CENTER);
        close.setContentDescription("Close");
        close.setOnClickListener(v -> dismissLanguages());
        FrameLayout.LayoutParams closeParams = new FrameLayout.LayoutParams(largeAuthText() ? closeSize : px(90), closeSize);
        closeParams.leftMargin = px(20);
        closeParams.topMargin = px(64);
        header.addView(close, closeParams);
        FrameLayout.LayoutParams titleParams = new FrameLayout.LayoutParams(-1, -2);
        titleParams.leftMargin = titleParams.rightMargin = px(42);
        titleParams.topMargin = titleTop;
        header.addView(title, titleParams);
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(false);
        scroll.setClipToPadding(false);
        scroll.setVerticalScrollBarEnabled(false);
        LinearLayout rows = new LinearLayout(this);
        rows.setOrientation(LinearLayout.VERTICAL);
        rows.setBackground(rounded(Color.WHITE, Color.rgb(224,226,229), px(42)));
        for (int i = 0; i < languages.length; i++) {
            final int choice = i;
            FrameLayout row = new FrameLayout(this);
            TextView name = overlayText(languages[i], 40, INK, false);
            name.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
            name.setMinHeight(Math.max(px(148), dp(48)));
            name.setPadding(px(42), px(16), px(114), px(16));
            row.addView(name, new FrameLayout.LayoutParams(-1, -2));
            CheckView check = new CheckView(this, i == 0);
            check.setContentDescription(i == 0 ? "Selected" : "Not selected");
            FrameLayout.LayoutParams checkParams = new FrameLayout.LayoutParams(px(48), px(48), Gravity.RIGHT | Gravity.CENTER_VERTICAL);
            checkParams.rightMargin = px(50);
            row.addView(check, checkParams);
            row.setContentDescription(languages[i] + (i == 0 ? ", selected" : ""));
            row.setOnClickListener(v -> { if (choice == 0) dismissLanguages(); else Toast.makeText(this, "Only the observed English (US) locale is implemented", Toast.LENGTH_SHORT).show(); });
            rows.addView(row, new LinearLayout.LayoutParams(-1, -2));
            if (i + 1 < languages.length) {
                View divider = new View(this);
                divider.setBackgroundColor(Color.rgb(218,221,224));
                rows.addView(divider, new LinearLayout.LayoutParams(-1, Math.max(1, px(1))));
            }
        }
        LinearLayout stack = new LinearLayout(this);
        stack.setOrientation(LinearLayout.VERTICAL);
        scroll.addView(stack, new ScrollView.LayoutParams(-1, -2));
        FrameLayout.LayoutParams scrollParams = new FrameLayout.LayoutParams(-1, -1);
        LinearLayout.LayoutParams listParams = new LinearLayout.LayoutParams(-1, -2);
        listParams.leftMargin = listParams.rightMargin = px(42);
        stack.addView(rows, listParams);
        sheet.addView(scroll, scrollParams);
        FrameLayout.LayoutParams sheetParams = new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER_HORIZONTAL);
        // The sheet is a sibling of the login scroller. Re-evaluate its header as insets change.
        languageOverlay = new FrameLayout(this) {
            @Override protected void onMeasure(int widthSpec, int heightSpec) {
                int left = login.getPaddingLeft(), right = login.getPaddingRight();
                int available = View.MeasureSpec.getSize(heightSpec) - login.getPaddingTop() - login.getPaddingBottom();
                sheetParams.width = NativeAuthLayoutPolicy.contentWidth(View.MeasureSpec.getSize(widthSpec),
                    left, right, getResources().getDisplayMetrics().density);
                int titleWidth = sheetParams.width - titleParams.leftMargin - titleParams.rightMargin;
                int headerHeight = titleTop + measureAuthHeight(title, titleWidth, px(78)) + px(47);
                int minimumHeight = headerHeight + 2 * Math.max(px(148), dp(48)) + px(64);
                int top = NativeAuthLayoutPolicy.languageSheetTop(available, px(688), minimumHeight);
                setPadding(left, login.getPaddingTop() + top, right, login.getPaddingBottom());
                boolean compact = NativeAuthLayoutPolicy.scrollLanguageHeader(available, minimumHeight);
                ViewGroup parent = compact ? stack : sheet;
                if (header.getParent() != parent) {
                    if (header.getParent() != null) ((ViewGroup) header.getParent()).removeView(header);
                    parent.addView(header, 0, new ViewGroup.LayoutParams(-1, headerHeight));
                    stack.setPadding(0, 0, 0, compact ? px(64) : 0);
                    scroll.scrollTo(0, 0);
                }
                header.getLayoutParams().height = headerHeight;
                scrollParams.topMargin = compact ? 0 : headerHeight;
                scrollParams.bottomMargin = compact ? 0 : px(64);
                super.onMeasure(widthSpec, heightSpec);
            }
            @Override protected void onDetachedFromWindow() {
                super.onDetachedFromWindow();
                login.setImportantForAccessibility(accessibility);
                login.setDescendantFocusability(focusability);
                if (!languageOpen && previousFocus != null && previousFocus.isAttachedToWindow()) previousFocus.requestFocus();
            }
        };
        languageOverlay.setBackgroundColor(Color.argb(153, 0, 0, 0));
        languageOverlay.setContentDescription("Dismiss language sheet");
        languageOverlay.setOnClickListener(v -> dismissLanguages());
        languageOverlay.addView(sheet, sheetParams);
        login.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        login.setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        addContentView(languageOverlay, new ViewGroup.LayoutParams(-1, -1));
        close.setFocusableInTouchMode(true);
        close.post(() -> { if (close.isAttachedToWindow()) close.requestFocus(); });
    }
    private void dismissLanguages() {
        languageOpen = false;
        if (languageOverlay != null && languageOverlay.getParent() instanceof ViewGroup) {
            ((ViewGroup) languageOverlay.getParent()).removeView(languageOverlay);
        }
        languageOverlay = null;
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
        detachLogin();
        if (core == null) core = NativeCoreSession.get(this);
        navigateFromChats(CoreCommand.init(), () -> {
            demo = true;
            languageOpen = false;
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
        Dialog cancelDialog = registrationCancel;
        registrationCancel = null;
        if (cancelDialog != null && cancelDialog.isShowing()) cancelDialog.dismiss();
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
        if(languageOpen){dismissLanguages();return;}
        if("registration".equals(authRoute) && !demo){confirmRegistrationCancel();return;}
        if("recovery".equals(authRoute) && !demo){returnFromRecovery();return;}
        if("name".equals(authRoute) && !demo){showRegistration();return;}
        if(demo && state!=null && !state.isNull("selected_thread")){backToChats();return;}
        if(demo){core.flush(null);showLogin();return;}
        super.onBackPressed();
    }

    private final class CheckView extends View {
        private final boolean checked;
        private final Paint paint=new Paint(Paint.ANTI_ALIAS_FLAG);
        CheckView(Context context,boolean checked){super(context);this.checked=checked;}
        @Override protected void onDraw(Canvas canvas){float s=getWidth()/48f;canvas.save();canvas.scale(s,s);paint.setStyle(checked?Paint.Style.FILL:Paint.Style.STROKE);paint.setStrokeWidth(5);paint.setColor(checked?BLUE:Color.rgb(147,151,154));canvas.drawRoundRect(3,3,45,45,7,7,paint);if(checked){paint.setStyle(Paint.Style.STROKE);paint.setStrokeCap(Paint.Cap.ROUND);paint.setStrokeJoin(Paint.Join.ROUND);paint.setStrokeWidth(5);paint.setColor(Color.WHITE);Path tick=new Path();tick.moveTo(14,24);tick.lineTo(21,30);tick.lineTo(33,17);canvas.drawPath(tick,paint);}canvas.restore();}
    }
    private final class BrandView extends View {
        private final boolean meta;
        private final Paint paint=new Paint(Paint.ANTI_ALIAS_FLAG);
        BrandView(Context context,boolean meta){super(context);this.meta=meta;}
        @Override protected void onDraw(Canvas canvas){
            canvas.save();
            if(meta){
                canvas.scale(getWidth()/164f,getHeight()/45f);
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(5);
                paint.setStrokeCap(Paint.Cap.ROUND);
                paint.setStrokeJoin(Paint.Join.ROUND);
                paint.setShader(new android.graphics.LinearGradient(2, 8, 47, 31, new int[]{Color.rgb(0,95,224), Color.rgb(0,129,250), Color.rgb(0,100,224)}, null, android.graphics.Shader.TileMode.CLAMP));
                Path infinity=new Path();
                
                
                
                
                
                
                
                canvas.drawPath(infinity,paint);
                paint.setShader(null);
                paint.setColor(Color.rgb(28,43,51));
                paint.setStrokeWidth(4.6f);
                paint.setStrokeCap(Paint.Cap.SQUARE);
                paint.setStrokeJoin(Paint.Join.MITER);
                Path word=new Path();
                
                
                word.quadTo(129,35,135,34.5f);
                
                canvas.drawPath(word,paint);
                paint.setStyle(Paint.Style.FILL);
            }else{canvas.scale(getWidth()/160f,getHeight()/160f);paint.setColor(Color.rgb(0,103,255));canvas.drawCircle(80,78,78,paint);Path tail=new Path();tail.moveTo(28,122);tail.lineTo(29,153);tail.quadTo(30,159,37,156);tail.lineTo(65,144);tail.close();canvas.drawPath(tail,paint);paint.setColor(Color.WHITE);Path bolt=new Path();bolt.moveTo(33,97);bolt.lineTo(59,55);bolt.quadTo(62,50,67,54);bolt.lineTo(92,70);bolt.lineTo(123,49);bolt.quadTo(130,46,128,54);bolt.lineTo(101,96);bolt.quadTo(98,101,93,98);bolt.lineTo(68,82);bolt.lineTo(39,103);bolt.quadTo(29,108,33,97);canvas.drawPath(bolt,paint);}
            canvas.restore();
        }
    }
}
