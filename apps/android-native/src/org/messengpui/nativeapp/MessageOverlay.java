package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Path;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/**
 * What a long press on a message opens: the chat dimmed, the held message bright where it was, a pill of
 * quick reactions beside it and a bar of actions at the bottom edge. The message is the live row drawn
 * again, so nothing is copied into a bitmap, and nothing here is kept after it is closed. It only shows
 * and reports presses: {@link NativeInboxView} decides what each one may do.
 */
final class MessageOverlay extends ViewGroup {
    interface Listener {
        /** A tap outside, or the held message left the screen. */
        void close();
        void action(MessageActions.Action action);
        /** Sends this reaction, or removes the viewer's own for an empty string. */
        void react(String emoji);
        void anotherReaction();
        /** The second press of Unsend. */
        void unsendConfirmed();
    }

    /** The row on screen that shows the held message, and the parts of it that are the message. */
    static final class Held {
        final View row;
        final List<View> parts;

        Held(View row, List<View> parts) {
            this.row = row;
            this.parts = parts;
        }
    }

    interface Source {
        /** Looked up again at every layout: null when the message is no longer on screen. */
        Held find();
    }

    /** What to show. */
    static final class Model {
        boolean reactions;
        /** The viewer's own reaction, or null. */
        String mine;
        MessageActions.Layout layout;
        /** What a screen reader says for the held message. */
        String description;
    }

    static final String CLOSE = "Close", MORE = "More", MORE_OPTIONS = "More options",
            UNSEND_TITLE = "Unsend for everyone?",
            UNSEND_NOTE = "This message will be unsent for everyone in the chat. Others may have already seen or forwarded it. Unsent messages can still be reported.",
            UNSEND = "Unsend for everyone", CANCEL = "Cancel", TITLE = "Message actions";
    /** {@link Palette#dimmed} is the background under this. */
    private static final int SCRIM = 0x99000000;

    private final Context context;
    private final Palette palette;
    private final float density;
    private final View safe;
    private final Source source;
    private final Listener listener;
    private final View scrim;
    private final HeldView held;
    private final LinearLayout pill, panel;
    private LinearLayout bar, sheet;
    private ScrollView scroll;
    private Model model;
    private boolean confirming, sheetOpen;
    /** The panel's height with only the bar in it: what the message keeps clear of, whatever opens over it. */
    private int barHeight;
    /** The held parts' outer edges in this view, and whether the message has been found at all. */
    private final int[] bounds = new int[4];
    private boolean found;
    private final ViewTreeObserver.OnGlobalLayoutListener follow = this::followRow;

    /**
     * @param safe the screen under this one, whose padding is what the system bars and the cutout take
     */
    MessageOverlay(Context context, Palette palette, float density, View safe, Source source, Listener listener) {
        super(context);
        this.context = context;
        this.palette = palette;
        this.density = density;
        this.safe = safe;
        this.source = source;
        this.listener = listener;
        setFocusable(true);
        setFocusableInTouchMode(true);
        if (android.os.Build.VERSION.SDK_INT >= 28) setAccessibilityPaneTitle(TITLE);
        scrim = new View(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        scrim.setBackgroundColor(SCRIM);
        scrim.setContentDescription(CLOSE);
        scrim.setOnClickListener(view -> listener.close());
        addView(scrim, new LayoutParams(-1, -1));
        held = new HeldView(context);
        held.setFocusable(true);
        held.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
        addView(held, new LayoutParams(0, 0));
        pill = new LinearLayout(context) {
            // Takes a tap between its buttons, so it does not close what is open.
            @Override public boolean onTouchEvent(MotionEvent event) { return true; }
        };
        pill.setPadding(dp(4), dp(2), dp(4), dp(2));
        pill.setBackground(rounded(raised(), dp(28)));
        pill.setElevation(dp(4));
        addView(pill, new LayoutParams(-2, -2));
        panel = new LinearLayout(context) {
            @Override public boolean onTouchEvent(MotionEvent event) { return true; }
        };
        panel.setOrientation(LinearLayout.VERTICAL);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(raised());
        float corner = dp(28);
        ground.setCornerRadii(new float[] {corner, corner, corner, corner, 0, 0, 0, 0});
        panel.setBackground(ground);
        panel.setElevation(dp(8));
        addView(panel, new LayoutParams(-1, -2));
    }

    void rise(NativeInboxView.Features features) { features.rise(scrim, pill, panel); }

    private int raised() { return raised(palette); }

    /** The color of the action bar, which the navigation bar under it takes on. */
    static int raised(Palette palette) { return palette.dark ? palette.surface : palette.background; }

    private static GradientDrawable rounded(int color, int radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(radius);
        return shape;
    }

    boolean confirming() { return confirming; }

    /** Draws the reactions and actions again, keeping More open. */
    void show(Model next) {
        model = next;
        held.setContentDescription(next.description);
        // The question on screen stays: a later read must not put other buttons where it is.
        if (confirming) return;
        buildPill();
        buildPanel();
        requestLayout();
    }

    /** The second step of Unsend. Cancel sits where the bar was, so a double press cannot unsend. */
    void confirmUnsend() {
        confirming = true;
        sheetOpen = false;
        pill.setVisibility(GONE);
        pill.removeAllViews();
        panel.removeAllViews();
        bar = sheet = null;
        scroll = null;
        LinearLayout question = new LinearLayout(context);
        question.setOrientation(LinearLayout.VERTICAL);
        TextView title = text(UNSEND_TITLE, 16, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        title.setPadding(dp(16), dp(16), dp(16), dp(4));
        question.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView note = text(UNSEND_NOTE, 14, palette.secondary);
        note.setPadding(dp(16), 0, dp(16), dp(12));
        question.addView(note, new LinearLayout.LayoutParams(-1, -2));
        TextView unsend = button(UNSEND, palette.danger, listener::unsendConfirmed);
        unsend.setContentDescription("Tap again to unsend this message for everyone");
        question.addView(unsend, new LinearLayout.LayoutParams(-1, -2));
        TextView cancel = button(CANCEL, palette.ink, listener::close);
        // At least as tall as the bar it replaces.
        cancel.setMinHeight(Math.max(dp(72), barHeight));
        question.addView(cancel, new LinearLayout.LayoutParams(-1, -2));
        ScrollView fits = new ScrollView(context);
        fits.addView(question, new LayoutParams(-1, -2));
        panel.addView(fits, new LinearLayout.LayoutParams(-1, -2));
        requestLayout();
        focusLater(unsend);
    }

    private void buildPill() {
        pill.removeAllViews();
        pill.setVisibility(model.reactions ? VISIBLE : GONE);
        if (!model.reactions) return;
        List<String> choices = MessageActions.reactionChoices(model.mine);
        int screen = context.getResources().getConfiguration().screenWidthDp;
        int each = Math.max(32, Math.min(48, (screen - 32) / (choices.size() + 1)));
        for (String emoji : choices) {
            boolean chosen = MessageActions.sameReaction(emoji, model.mine);
            TextView button = button(emoji, palette.ink, () -> listener.react(chosen ? "" : emoji));
            button.setContentDescription((chosen ? "Remove your reaction " : "Send reaction ") + emoji);
            if (chosen) button.setBackground(rounded(palette.chip, dp(22)));
            pill.addView(emojiSized(button), new LinearLayout.LayoutParams(dp(each), dp(44)));
        }
        TextView more = button("+", palette.link, listener::anotherReaction);
        more.setContentDescription("More emojis");
        pill.addView(emojiSized(more), new LinearLayout.LayoutParams(dp(each), dp(44)));
    }

    /** A fixed size: the pill holds one line whatever the text size is. */
    private TextView emojiSized(TextView button) {
        button.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 24);
        button.setPadding(0, 0, 0, 0);
        return button;
    }

    private void buildPanel() {
        panel.removeAllViews();
        bar = sheet = null;
        scroll = null;
        MessageActions.Layout layout = model.layout;
        if (sheetOpen && !layout.more.isEmpty()) {
            sheet = new LinearLayout(context);
            sheet.setOrientation(LinearLayout.VERTICAL);
            for (MessageActions.Action action : layout.more) {
                int color = removal(action) ? palette.danger : palette.ink;
                TextView row = button(action.label, color, () -> listener.action(action));
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(dp(16), dp(16), dp(16), dp(16));
                row.setMinHeight(dp(56));
                row.setCompoundDrawablePadding(dp(16));
                row.setCompoundDrawablesRelative(icon(action, color), null, null, null);
                sheet.addView(row, new LinearLayout.LayoutParams(-1, -2));
            }
            scroll = new ScrollView(context);
            scroll.addView(sheet, new LayoutParams(-1, -2));
            panel.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        } else sheetOpen = false;
        if (layout.bar.isEmpty() && !layout.hasMore) return;
        bar = new LinearLayout(context);
        for (MessageActions.Action action : layout.bar) addToBar(action.label, action, () -> listener.action(action));
        if (layout.hasMore) {
            TextView more = addToBar(MORE, null, this::toggleSheet);
            more.setContentDescription(MORE_OPTIONS);
            more.setEnabled(!layout.more.isEmpty());
        }
        panel.addView(bar, new LinearLayout.LayoutParams(-1, -2));
    }

    private static boolean removal(MessageActions.Action action) {
        return action == MessageActions.Action.REMOVE_FOR_YOU || action == MessageActions.Action.REMOVE_FROM_DEVICE;
    }

    private void toggleSheet() {
        sheetOpen = !sheetOpen;
        buildPanel();
        requestLayout();
        if (sheetOpen && sheet != null) focusLater(sheet.getChildAt(0));
    }

    private TextView addToBar(String label, MessageActions.Action action, Runnable press) {
        TextView button = button(label, palette.ink, press);
        button.setTextSize(12);
        button.setPadding(dp(2), dp(8), dp(2), dp(8));
        button.setMinHeight(dp(64));
        button.setCompoundDrawablePadding(dp(4));
        button.setCompoundDrawablesRelative(null, icon(action, palette.ink), null, null);
        bar.addView(button, new LinearLayout.LayoutParams(0, -2, 1));
        return button;
    }

    private MessageActionIcon icon(MessageActions.Action action, int color) {
        return new MessageActionIcon(action, color, dp(24))
                .mirrored(context.getResources().getConfiguration().getLayoutDirection() == View.LAYOUT_DIRECTION_RTL);
    }

    private TextView text(String value, int sp, int color) {
        TextView view = new TextView(context);
        view.setText(value);
        view.setTextSize(sp);
        view.setTextColor(color);
        return view;
    }

    private TextView button(String value, int color, Runnable press) {
        TextView button = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(value);
        button.setTextSize(16);
        button.setTextColor(color);
        button.setGravity(Gravity.CENTER);
        button.setPadding(dp(16), dp(16), dp(16), dp(16));
        button.setFocusable(true);
        button.setOnClickListener(view -> press.run());
        return button;
    }

    /** Puts a screen reader's focus on the held message. */
    void focusMessage() { focusLater(held); }

    private void focusLater(View view) {
        post(() -> {
            if (view.getParent() != null) {
                view.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null);
            }
        });
    }

    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        getViewTreeObserver().addOnGlobalLayoutListener(follow);
    }

    @Override protected void onDetachedFromWindow() {
        getViewTreeObserver().removeOnGlobalLayoutListener(follow);
        super.onDetachedFromWindow();
    }

    /** A turned or resized window has other places for everything. */
    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        super.onSizeChanged(width, height, oldWidth, oldHeight);
        if (oldWidth != 0 && width != oldWidth) post(listener::close);
    }

    /** The list can move under this view: the keyboard closing, a picture arriving. */
    private void followRow() {
        Held now = source.find();
        if (now == null) {
            if (found) listener.close();
            return;
        }
        int[] edges = edges(now);
        if (edges == null) return;
        for (int i = 0; i < 4; i++) {
            if (edges[i] != bounds[i]) {
                requestLayout();
                return;
            }
        }
    }

    /** Left, top, right and bottom of the held parts in this view's coordinates, or null with no parts. */
    private int[] edges(Held now) {
        if (now.parts.isEmpty()) return null;
        int[] row = new int[2], self = new int[2];
        now.row.getLocationInWindow(row);
        getLocationInWindow(self);
        int left = Integer.MAX_VALUE, top = Integer.MAX_VALUE, right = Integer.MIN_VALUE, bottom = Integer.MIN_VALUE;
        for (View part : now.parts) {
            int partLeft = left(part, now.row), partTop = top(part, now.row);
            left = Math.min(left, partLeft);
            top = Math.min(top, partTop);
            right = Math.max(right, partLeft + part.getWidth());
            bottom = Math.max(bottom, partTop + part.getHeight());
        }
        int x = row[0] - self[0], y = row[1] - self[1];
        return new int[] {x + left, y + top, x + right, y + bottom};
    }

    /** Where a part lies in its row. A picture of a grid sits inside the row's strip of them. */
    private static int left(View part, View row) {
        int left = part.getLeft();
        for (Object in = part.getParent(); in != row && in instanceof View; in = ((View) in).getParent()) {
            left += ((View) in).getLeft();
        }
        return left;
    }

    private static int top(View part, View row) {
        int top = part.getTop();
        for (Object in = part.getParent(); in != row && in instanceof View; in = ((View) in).getParent()) {
            top += ((View) in).getTop();
        }
        return top;
    }

    @Override protected void onMeasure(int widthSpec, int heightSpec) {
        int width = MeasureSpec.getSize(widthSpec), height = MeasureSpec.getSize(heightSpec);
        setMeasuredDimension(width, height);
        scrim.measure(exactly(width), exactly(height));
        // The panel reaches the bottom and side edges, with its buttons clear of the bars and the cutout.
        int left = safe.getPaddingLeft(), right = safe.getPaddingRight(), bottom = safe.getPaddingBottom();
        if (panel.getPaddingLeft() != left || panel.getPaddingRight() != right || panel.getPaddingBottom() != bottom) {
            panel.setPadding(left, 0, right, bottom);
        }
        panel.measure(exactly(width), atMost(height - safe.getPaddingTop()));
        pill.measure(atMost(width), atMost(height));
        if (!sheetOpen && !confirming) barHeight = panel.getMeasuredHeight();
    }

    private static int exactly(int size) { return MeasureSpec.makeMeasureSpec(Math.max(0, size), MeasureSpec.EXACTLY); }

    private static int atMost(int size) { return MeasureSpec.makeMeasureSpec(Math.max(0, size), MeasureSpec.AT_MOST); }

    @Override protected void onLayout(boolean changed, int l, int t, int r, int b) {
        int width = r - l, height = b - t;
        scrim.layout(0, 0, width, height);
        panel.layout(0, height - panel.getMeasuredHeight(), width, height);
        int edge = dp(8), gap = dp(8);
        int areaTop = safe.getPaddingTop() + edge, areaBottom = height - barHeight - gap;
        int pillHeight = model != null && model.reactions && !confirming ? pill.getMeasuredHeight() : 0;
        int pillWidth = pill.getMeasuredWidth();
        int minLeft = safe.getPaddingLeft() + edge, maxRight = width - safe.getPaddingRight() - edge;
        Held now = source.find();
        int[] message = now == null ? null : edges(now);
        if (message == null) {
            held.layout(0, 0, 0, 0);
            int left = (width - pillWidth) / 2, top = Math.max(areaTop, areaBottom - pillHeight);
            pill.layout(left, top, left + pillWidth, top + pillHeight);
            return;
        }
        found = true;
        System.arraycopy(message, 0, bounds, 0, 4);
        MessageOverlayPlacement place = MessageOverlayPlacement.place(areaTop, areaBottom, message[1],
                message[3] - message[1], pillHeight, gap);
        held.show(now, place.top - place.slotTop);
        held.measure(exactly(message[2] - message[0]), exactly(place.slotBottom - place.slotTop));
        held.layout(message[0], place.slotTop, message[2], place.slotBottom);
        held.invalidate();
        // The pill keeps to the side of the screen the message is on, so right-to-left needs no case of its own.
        boolean trailing = message[0] + message[2] > width;
        int left = trailing ? message[2] - pillWidth : message[0];
        left = Math.max(minLeft, Math.min(left, maxRight - pillWidth));
        pill.layout(left, place.pillTop, left + pillWidth, place.pillTop + pillHeight);
    }

    private int dp(float value) { return Math.round(value * density); }

    /** Draws the held parts of the live row, where this view was put rather than where the row is. */
    private final class HeldView extends View {
        private Held shown;
        /** The message's top edge less this view's. Negative when it starts above what is shown. */
        private int offset;
        private final Path clip = new Path();

        HeldView(Context context) { super(context); }

        /** A press on the message does not close what was opened on it. */
        @Override public boolean onTouchEvent(MotionEvent event) { return true; }

        void show(Held next, int top) {
            shown = next;
            offset = top;
        }

        @Override public CharSequence getAccessibilityClassName() { return "android.widget.TextView"; }

        @Override protected void onDraw(Canvas canvas) {
            if (shown == null) return;
            // A list that was rebound since the layout may hold another message in this row.
            Held now = source.find();
            if (now == null || now.row != shown.row) return;
            int left = Integer.MAX_VALUE, top = Integer.MAX_VALUE;
            for (View part : now.parts) {
                left = Math.min(left, left(part, now.row));
                top = Math.min(top, top(part, now.row));
            }
            for (View part : now.parts) {
                int save = canvas.save();
                canvas.translate(left(part, now.row) - left, top(part, now.row) - top + offset);
                // A picture and a card round their corners with an outline, which drawing by hand leaves out.
                if (part.getClipToOutline()) {
                    float radius = dp(part instanceof LinkCardView ? 16 : part instanceof FrameLayout ? 18 : 14);
                    clip.reset();
                    clip.addRoundRect(0, 0, part.getWidth(), part.getHeight(), radius, radius, Path.Direction.CW);
                    canvas.clipPath(clip);
                }
                part.draw(canvas);
                canvas.restoreToCount(save);
            }
        }
    }
}
