package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.graphics.drawable.RippleDrawable;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.animation.DecelerateInterpolator;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupWindow;
import android.widget.TextView;
import java.util.List;

/**
 * What {@link CallActivity} shows: the other person, or the group, on paper in the colors of their picture, over a row
 * of keys. For a group, tiles of the people in its call take the place of that once there are some.
 */
final class CallStage extends FrameLayout {
    static final int RED = 0xffe53935, GREEN = 0xff2e9e4f, KEY = 0x33ffffff;
    private static final int INK = 0xffffffff, FACE_DP = 144, KEY_DP = 64, SWAP_MS = 150;

    private final LinearLayout keys;
    private final TextView status;
    private final android.graphics.Rect folded = new android.graphics.Rect();
    private final CallPaper paper;
    /** What is seen without pictures, what is instead of it with them, and what of that can hide. */
    private final View sheet;
    private final LinearLayout person;
    private final FrameLayout head;
    private final View[] shades = new View[2];
    private final TextView time, flip;
    private boolean pictures, controls = true;
    private final ImageView face;
    private final TextView title;
    /** Who is in the call of a group, or null for a call with one person. */
    private final CallGrid people;
    /** Under the group's name while nobody is there: whom to ring. */
    private final LinearLayout asks;
    private final TextView whole;
    private boolean crowd;

    /** @param picture the other person's or the group's, or null */
    CallStage(Activity activity, String name, Bitmap picture, boolean group, Runnable flips) {
        super(activity);
        paper = new CallPaper(pixels(picture));
        // What is behind the tiles.
        if (group) setBackgroundColor(0xff0f1113);
        sheet = new View(activity);
        sheet.setBackground(paper);
        addView(sheet, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        // White is read on any picture then.
        for (int i = 0; i < 2; i++) {
            shades[i] = new View(activity);
            shades[i].setBackground(new GradientDrawable(i == 0 ? GradientDrawable.Orientation.TOP_BOTTOM : GradientDrawable.Orientation.BOTTOM_TOP,
                    new int[]{0xb0000000, 0x70000000, 0}));
            shades[i].setAlpha(0);
            addView(shades[i], new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(i == 0 ? 140 : 240), i == 0 ? Gravity.TOP : Gravity.BOTTOM));
        }
        setClickable(true); // Nothing reaches the page below.
        LinearLayout screen = new LinearLayout(activity);
        screen.setOrientation(LinearLayout.VERTICAL);
        screen.setGravity(Gravity.CENTER_HORIZONTAL);
        addView(screen, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        person = new LinearLayout(activity);
        person.setOrientation(LinearLayout.VERTICAL);
        person.setGravity(Gravity.CENTER_HORIZONTAL);
        person.setPadding(dp(24), 0, dp(24), 0);
        FrameLayout middle = new FrameLayout(activity);
        middle.addView(person, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        screen.addView(middle, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        person.addView(new View(activity), new LinearLayout.LayoutParams(1, 0, 2));
        face = new ImageView(activity);
        face.setScaleType(ImageView.ScaleType.CENTER_CROP);
        face.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, Outline outline) { outline.setOval(0, 0, view.getWidth(), view.getHeight()); }
        });
        face.setClipToOutline(true);
        if (picture != null) face.setImageBitmap(picture);
        else { face.setBackground(round(KEY)); face.setImageDrawable(ChatHeaderIcon.drawable(group ? ChatHeaderIcon.Icon.PEOPLE : ChatHeaderIcon.Icon.PERSON, INK)); }
        person.addView(face, new LinearLayout.LayoutParams(dp(FACE_DP), dp(FACE_DP)));
        title = text(name, 32, INK);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        title.setMaxLines(2);
        title.setEllipsize(android.text.TextUtils.TruncateAt.END);
        title.setPadding(0, dp(40), 0, dp(8));
        person.addView(title);
        status = text("", 17, INK);
        status.setFontFeatureSettings("tnum"); // The time does not shake as it counts.
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_NONE);
        person.addView(status);
        people = group ? new CallGrid(activity) : null;
        asks = new LinearLayout(activity);
        asks.setOrientation(LinearLayout.VERTICAL);
        asks.setGravity(Gravity.CENTER_HORIZONTAL);
        asks.setVisibility(group ? INVISIBLE : GONE);
        whole = pill("Ring everyone", INK, paper.ground());
        asks.addView(whole);
        TextView some = pill("Choose people", 0, INK);
        some.setOnClickListener(view -> { view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY); choosesPeople.run(); });
        asks.addView(some);
        LinearLayout.LayoutParams under = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        under.topMargin = dp(16);
        person.addView(asks, under);
        if (group) {
            people.setVisibility(INVISIBLE);
            LayoutParams below = new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
            below.setMargins(dp(12), headed(), dp(12), dp(16));
            middle.addView(people, below);
        }
        person.addView(new View(activity), new LinearLayout.LayoutParams(1, 0, 3));
        head = new FrameLayout(activity);
        LinearLayout names = new LinearLayout(activity);
        names.setOrientation(LinearLayout.VERTICAL);
        TextView small = text(name, 18, INK);
        small.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        small.setGravity(Gravity.START);
        small.setSingleLine();
        small.setEllipsize(android.text.TextUtils.TruncateAt.END);
        names.addView(small);
        time = text("", 14, INK);
        time.setGravity(Gravity.START);
        time.setFontFeatureSettings("tnum");
        names.addView(time);
        LayoutParams beside = new LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.START | Gravity.CENTER_VERTICAL);
        beside.setMarginEnd(dp(64));
        head.addView(names, beside);
        // The camera of a group is not used yet.
        flip = button(view -> { if (group) choosesPeople.run(); else flips.run(); });
        flip.setContentDescription(group ? "People" : "Switch camera");
        flip.setTooltipText(flip.getContentDescription());
        flip.setTag(group ? ChatHeaderIcon.Icon.PEOPLE : ChatHeaderIcon.Icon.FLIP);
        dress(flip, KEY, INK);
        head.addView(flip, new LayoutParams(dp(48), dp(48), Gravity.END | Gravity.CENTER_VERTICAL));
        head.setVisibility(GONE);
        addView(head, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, headed(), Gravity.TOP));
        keys = new LinearLayout(activity);
        keys.setGravity(Gravity.CENTER);
        keys.setPadding(dp(24), 0, dp(24), 0);
        screen.addView(keys);
        setOnApplyWindowInsetsListener((view, insets) -> {
            screen.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), dp(group ? 20 : 40) + insets.getSystemWindowInsetBottom());
            head.setPadding(dp(20) + insets.getSystemWindowInsetLeft(), 0, dp(16) + insets.getSystemWindowInsetRight(), 0);
            head.setTranslationY(insets.getSystemWindowInsetTop());
            return insets;
        });
    }

    /** Small, since only its colors count. */
    private static int[] pixels(Bitmap picture) {
        if (picture == null) return new int[0];
        Bitmap small = Bitmap.createScaledBitmap(picture, 32, 32, true);
        int[] all = new int[32 * 32];
        small.getPixels(all, 0, 32, 0, 0, 32, 32);
        return all;
    }

    void say(String words) {
        if (words.contentEquals(status.getText())) return;
        status.setText(words);
        time.setText(words);
    }

    /** The pictures of the call lie under this view: with them the paper and the face go, and touches pass between the keys. */
    void pictures(boolean on) {
        if (pictures == on) return;
        pictures = on;
        setClickable(!on);
        if (on) paper.waiting(false);
        fade(sheet, !on);
        fade(person, !on);
        fade(head, on && controls);
        for (View shade : shades) fade(shade, on && controls);
    }

    /** What "People" and "Choose people" open. */
    Runnable choosesPeople = () -> {};

    /** These are in the call of the group, or rung for it. */
    void crowd(List<CallParty.Guest> guests, java.util.Map<String, Bitmap> faces) {
        List<CallParty.Guest> tiles = CallParty.tiles(guests);
        // The last one to go is seen until the tiles are gone.
        boolean some = !tiles.isEmpty();
        if (some) people.show(tiles, faces);
        if (crowd == some) return;
        crowd = some;
        fade(sheet, !some);
        fade(person, !some);
        fade(people, some);
        fade(head, some);
    }

    /** Whether people can be rung, and what rings all of them at once, or null where they are too many for that. */
    void asks(boolean on, Runnable everyone) {
        whole.setVisibility(everyone == null ? GONE : VISIBLE);
        whole.setOnClickListener(view -> { view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY); if (everyone != null) everyone.run(); });
        if (on != (asks.getVisibility() == VISIBLE)) { if (on) fade(asks, true); else asks.setVisibility(INVISIBLE); }
    }

    boolean controls() { return controls; }

    /** The keys and the name over the pictures. Without pictures they always stay. */
    void controls(boolean on) {
        if (controls == on) return;
        controls = on;
        fade(keys, on);
        fade(head, on && pictures);
        for (View shade : shades) fade(shade, on && pictures);
    }

    /** Whether there is a camera to turn around. */
    void flips(boolean on) { flip.setVisibility(on ? VISIBLE : GONE); }

    /** How much at the top or the bottom is drawn over the pictures, in dp. */
    int edge(boolean top) {
        int inset = getRootWindowInsets() == null ? 0 : top ? getRootWindowInsets().getSystemWindowInsetTop() : getRootWindowInsets().getSystemWindowInsetBottom();
        int all = !controls ? inset : top ? inset + headed() : inset + dp(40) + keys.getHeight();
        return Math.round(all / getResources().getDisplayMetrics().density);
    }

    /** How high the name over the pictures or tiles is, which grows with the phone's text size. */
    private int headed() { return Math.round(dp(64) * Math.max(1, Math.min(2, getResources().getConfiguration().fontScale * .85f))); }

    /** Whether there is a key here, in this view. */
    boolean keyAt(float x, float y) { return y > getHeight() - dp(edge(false)) || y < dp(edge(true)); }

    /** Hidden things take no touches, and come back where they were. */
    private static void fade(View view, boolean in) {
        view.animate().cancel();
        if (in) { if (view.getVisibility() != VISIBLE) { view.setAlpha(0); view.setVisibility(VISIBLE); } view.animate().alpha(1).setDuration(SWAP_MS).withEndAction(null); }
        else view.animate().alpha(0).setDuration(SWAP_MS).withEndAction(() -> view.setVisibility(INVISIBLE));
    }

    /** Said once and read out, as the last thing. */
    void farewell(String words) {
        paper.waiting(false);
        if (people != null) { people.animate().alpha(.4f).setDuration(SWAP_MS); flip.setVisibility(GONE); asks.setVisibility(INVISIBLE); }
        say(words);
        announceForAccessibility(words);
        for (int i = 0; i < keys.getChildCount(); i++) ((ViewGroup) keys.getChildAt(i)).getChildAt(0).setEnabled(false);
        keys.animate().alpha(.4f).setDuration(SWAP_MS);
    }

    /** Whether someone is being waited for, for which the paper moves. */
    void waiting(boolean on) { paper.waiting(on); }

    /** In a low window, as with the phone on its side, the group's picture makes room for what is under its name. */
    @Override protected void onMeasure(int width, int height) {
        if (people != null) {
            boolean low = MeasureSpec.getSize(height) < dp(600);
            face.getLayoutParams().width = face.getLayoutParams().height = dp(low ? 48 : FACE_DP);
            title.setPadding(0, dp(low ? 4 : 40), 0, dp(low ? 0 : 8));
            asks.setOrientation(low ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
            ((LinearLayout.LayoutParams) asks.getLayoutParams()).topMargin = dp(low ? 4 : 16);
        }
        super.onMeasure(width, height);
    }

    /** The paper is folded around wherever the picture came to be. */
    @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        super.onLayout(changed, left, top, right, bottom);
        android.graphics.Rect at = new android.graphics.Rect(0, 0, face.getWidth(), face.getHeight());
        offsetDescendantRectToMyCoords(face, at);
        if (at.equals(folded) && !changed) return;
        folded.set(at);
        paper.setBounds(0, 0, right - left, bottom - top);
        paper.around(at.exactCenterX(), at.exactCenterY(), at.width() / 2f);
    }

    /** Takes the keys away, for others that come in the same place. */
    void clearKeys() {
        if (keys.getChildCount() == 0) return;
        keys.removeAllViews();
        keys.setAlpha(0);
        keys.animate().alpha(1).setDuration(SWAP_MS);
    }

    TextView key(ChatHeaderIcon.Icon icon, String label, int fill, View.OnClickListener act) {
        LinearLayout column = new LinearLayout(getContext());
        column.setOrientation(LinearLayout.VERTICAL);
        column.setGravity(Gravity.CENTER_HORIZONTAL);
        TextView button = button(act);
        column.addView(button, new LinearLayout.LayoutParams(dp(KEY_DP), dp(KEY_DP)));
        TextView words = text("", 13, INK);
        words.setSingleLine();
        words.setEllipsize(android.text.TextUtils.TruncateAt.END);
        words.setPadding(0, dp(8), 0, 0);
        words.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        words.setOnClickListener(view -> { if (button.isEnabled()) button.performClick(); });
        column.addView(words);
        keys.addView(column, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        name(button, icon, label);
        dress(button, fill, INK);
        return button;
    }

    private TextView button(View.OnClickListener act) {
        TextView button = new TextView(getContext());
        button.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override public void onInitializeAccessibilityNodeInfo(View host, android.view.accessibility.AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(host, info);
                info.setClassName("android.widget.Button");
            }
        });
        button.setOnClickListener(view -> {
            view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
            act.onClick(view);
        });
        return button;
    }

    /** What a key is, which can change while it is there. */
    void name(TextView button, ChatHeaderIcon.Icon icon, String label) {
        if (button.getTag() == icon && label.contentEquals(button.getContentDescription())) return;
        button.setContentDescription(label);
        ((TextView) ((ViewGroup) button.getParent()).getChildAt(1)).setText(label);
        button.setTag(icon);
        if (button.getBackground() != null) dress(button, button.isActivated() ? INK : KEY, button.isActivated() ? inked() : INK);
    }

    /** A key that is on is white, as in the phone's own calls. */
    void shown(TextView button, boolean on) {
        if (button.isActivated() == on && button.isSelected() == on) return;
        button.setActivated(on);
        button.setSelected(on);
        dress(button, on ? INK : KEY, on ? inked() : INK);
    }

    /** One line of {@link #choose}. */
    static final class Choice {
        final ChatHeaderIcon.Icon icon;
        final String label;
        final boolean now;
        final Runnable act;
        Choice(ChatHeaderIcon.Icon icon, String label, boolean now, Runnable act) { this.icon = icon; this.label = label; this.now = now; this.act = act; }
    }

    /** A menu over a key, from which one is chosen. */
    PopupWindow choose(View key, List<Choice> choices) {
        LinearLayout list = new LinearLayout(getContext());
        list.setOrientation(LinearLayout.VERTICAL);
        list.setPadding(0, dp(8), 0, dp(8));
        GradientDrawable card = new GradientDrawable();
        card.setColor(paper.ground());
        card.setCornerRadius(dp(20));
        list.setBackground(card);
        list.setClipToOutline(true);
        int width = Math.min(getWidth() - dp(32), dp(264));
        PopupWindow window = new PopupWindow(list, width, ViewGroup.LayoutParams.WRAP_CONTENT, true);
        for (Choice choice : choices) {
            TextView row = text(choice.label, 16, INK);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setSingleLine();
            row.setEllipsize(android.text.TextUtils.TruncateAt.END);
            row.setPadding(dp(16), 0, dp(20), 0);
            row.setCompoundDrawablePadding(dp(12));
            Drawable icon = ChatHeaderIcon.drawable(choice.icon, INK), tick = choice.now ? ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.TICK, INK) : null;
            icon.setBounds(0, 0, dp(40), dp(40));
            if (tick != null) tick.setBounds(0, 0, dp(40), dp(40));
            row.setCompoundDrawablesRelative(icon, null, tick, null);
            row.setBackground(new RippleDrawable(ColorStateList.valueOf(0x40ffffff), null, new android.graphics.drawable.ColorDrawable(INK)));
            row.setAccessibilityDelegate(new View.AccessibilityDelegate() {
                @Override public void onInitializeAccessibilityNodeInfo(View host, android.view.accessibility.AccessibilityNodeInfo info) {
                    super.onInitializeAccessibilityNodeInfo(host, info);
                    info.setClassName("android.widget.RadioButton");
                    info.setCheckable(true);
                    info.setChecked(choice.now);
                }
            });
            row.setOnClickListener(view -> {
                view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
                window.dismiss();
                choice.act.run();
            });
            list.addView(row, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(56)));
        }
        window.setElevation(dp(8));
        window.setOutsideTouchable(true);
        window.setAnimationStyle(0);
        int[] at = new int[2];
        key.getLocationInWindow(at);
        int left = Math.max(dp(16), Math.min(getWidth() - dp(16) - width, at[0] + (key.getWidth() - width) / 2));
        window.showAtLocation(this, Gravity.TOP | Gravity.LEFT, left, Math.max(dp(16), at[1] - dp(12) - dp(16 + 56 * choices.size())));
        // It grows out of its key.
        list.setPivotX(at[0] + key.getWidth() / 2f - left);
        list.setPivotY(dp(16 + 56 * choices.size()));
        list.setScaleX(.85f);
        list.setScaleY(.85f);
        list.setAlpha(0);
        list.animate().scaleX(1).scaleY(1).alpha(1).setDuration(120).setInterpolator(new DecelerateInterpolator());
        return window;
    }

    /** What is drawn on white has the paper's color. */
    private int inked() { return paper.ground(); }

    private void dress(TextView button, int fill, int ink) {
        LayerDrawable face = new LayerDrawable(new Drawable[]{round(fill), ChatHeaderIcon.drawable((ChatHeaderIcon.Icon) button.getTag(), ink)});
        face.setLayerInset(1, dp(6), dp(6), dp(6), dp(6));
        button.setBackground(new RippleDrawable(ColorStateList.valueOf(0x40ffffff & (ink | 0xff000000)), face, null));
    }

    private TextView pill(String label, int fill, int ink) {
        TextView pill = button(view -> {});
        pill.setText(label);
        pill.setTextSize(16);
        pill.setTextColor(ink);
        pill.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        pill.setGravity(Gravity.CENTER);
        pill.setMinHeight(dp(48));
        pill.setPadding(dp(24), 0, dp(24), 0);
        GradientDrawable shape = new GradientDrawable(), edge = new GradientDrawable();
        shape.setColor(fill);
        shape.setCornerRadius(dp(24));
        edge.setColor(INK);
        edge.setCornerRadius(dp(24));
        pill.setBackground(new RippleDrawable(ColorStateList.valueOf(0x40ffffff & (ink | 0xff000000)), shape, edge));
        return pill;
    }

    private TextView text(String words, int sp, int color) {
        TextView view = new TextView(getContext());
        view.setText(words);
        view.setTextSize(sp);
        view.setTextColor(color);
        view.setGravity(Gravity.CENTER);
        return view;
    }

    private static GradientDrawable round(int color) {
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(color);
        return circle;
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    @Override protected void onDetachedFromWindow() {
        super.onDetachedFromWindow();
        paper.stop();
    }
}
