package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Outline;
import android.graphics.Rect;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.format.Formatter;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.Window;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/**
 * What waits above the message box, over the whole screen: the picture itself, the words that go with it, and what
 * can be done to it before it is sent. Leaving it keeps everything. Main thread.
 */
final class SendPreview {
    interface Host {
        /** Sends all of them. The preview is gone and has given its words back. */
        void send();
        /** Opens the editor over this for a photo. */
        void edit(MediaSends.Item item);
        /** Something about one of them, or how many there are, is different. */
        void changed();
        /** Gone. The files stay with the message box, which gets the words back. */
        void closed(String words);
    }

    private static final int EDGE = 1600, STRIP_DP = 56;
    /** Pictures kept large: the one on show and the last ones before it. */
    private static final int LARGE = 3;
    private static final int INK = Color.WHITE, MUTED = 0xCCFFFFFF, FIELD = 0xFF2C2C2E, SCRIM = 0x99000000;

    private final Activity activity;
    private final Palette palette;
    private final MediaSends sends;
    final boolean encrypted;
    private final Host host;
    final List<MediaSends.Item> items;
    private final List<ImageView> strip = new ArrayList<>();
    /** Lately on show, the newest last. */
    private final List<MediaSends.Item> large = new ArrayList<>();
    private Dialog dialog;
    private ImageView picture;
    private TextView words, note, hd, once, edit, remove;
    private LinearLayout thumbs;
    private HorizontalScrollView shelf;
    private EditText caption;
    private int at;
    private boolean closed;
    private MediaSends.Item asked;

    SendPreview(Activity activity, Palette palette, MediaSends sends, List<MediaSends.Item> items,
            MediaSends.Item first, boolean encrypted, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.sends = sends;
        this.items = items;
        at = Math.max(0, items.indexOf(first));
        this.encrypted = encrypted;
        this.host = host;
    }

    void show(String words) {
        dialog = new Dialog(activity, android.R.style.Theme_Material_NoActionBar);
        Context context = dialog.getContext();
        LinearLayout root = new LinearLayout(context);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setFitsSystemWindows(true);

        FrameLayout stage = new FrameLayout(context);
        picture = new ImageView(context);
        picture.setScaleType(ImageView.ScaleType.FIT_CENTER);
        stage.addView(picture, new FrameLayout.LayoutParams(-1, -1));
        this.words = text(context, 16, INK);
        this.words.setGravity(Gravity.CENTER);
        this.words.setPadding(dp(32), 0, dp(32), 0);
        stage.addView(this.words, new FrameLayout.LayoutParams(-1, -2, Gravity.CENTER));
        note = text(context, 14, INK);
        note.setBackground(round(SCRIM, 14));
        note.setPadding(dp(12), dp(4), dp(12), dp(4));
        FrameLayout.LayoutParams low = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        low.setMargins(dp(16), 0, dp(16), dp(12));
        stage.addView(note, low);

        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(4), dp(8), dp(8), dp(8));
        top.addView(button(context, "✕", "Back", 22, this::close), new LinearLayout.LayoutParams(dp(48), dp(48)));
        top.addView(new View(context), new LinearLayout.LayoutParams(0, 1, 1));
        hd = chip(context, "HD", () -> {
            current().hd = !current().hd;
            refresh();
        });
        once = chip(context, "View once", () -> {
            current().once = !current().once;
            refresh();
            host.changed();
        });
        edit = chip(context, "Edit", () -> host.edit(current()));
        remove = chip(context, "Remove", this::remove);
        for (TextView one : new TextView[] {hd, once, edit, remove}) top.addView(one, new LinearLayout.LayoutParams(-2, dp(48)));
        root.addView(top, new LinearLayout.LayoutParams(-1, -2));
        root.addView(stage, new LinearLayout.LayoutParams(-1, 0, 1));

        thumbs = new LinearLayout(context);
        thumbs.setPadding(dp(12), dp(8), dp(12), 0);
        shelf = new HorizontalScrollView(context);
        shelf.setHorizontalScrollBarEnabled(false);
        shelf.addView(thumbs);
        root.addView(shelf, new LinearLayout.LayoutParams(-1, -2));

        LinearLayout foot = new LinearLayout(context);
        foot.setGravity(Gravity.BOTTOM);
        foot.setPadding(dp(16), dp(8), dp(12), dp(8));
        caption = ForwardSheet.captionField(activity, null, words == null ? "" : words);
        caption.setTextColor(INK);
        caption.setHintTextColor(MUTED);
        caption.setTextSize(16);
        caption.setBackground(round(FIELD, 24));
        caption.setPadding(dp(16), dp(12), dp(16), dp(12));
        caption.setMinHeight(dp(48));
        foot.addView(caption, new LinearLayout.LayoutParams(0, -2, 1));
        TextView send = button(context, "", "Send", 16, this::send);
        LinearLayout.LayoutParams end = new LinearLayout.LayoutParams(dp(48), dp(48));
        end.setMarginStart(dp(8));
        foot.addView(send, end);
        send.setTextColor(palette.inkOn(palette.outgoing));
        android.graphics.drawable.Drawable arrow = ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.SEND, palette.inkOn(palette.outgoing));
        send.setBackground(new android.graphics.drawable.LayerDrawable(new android.graphics.drawable.Drawable[] {
                round(palette.outgoing, 24), arrow}));
        root.addView(foot, new LinearLayout.LayoutParams(-1, -2));

        dialog.setContentView(root);
        Window window = dialog.getWindow();
        LockGate.guard(window);
        window.setBackgroundDrawable(new ColorDrawable(Color.BLACK));
        window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        window.setStatusBarColor(Color.BLACK);
        window.setNavigationBarColor(Color.BLACK);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN);
        FullScreen.statusIcons(window, true);
        FullScreen.footIcons(window, true);
        dialog.setOnDismissListener(d -> ended());
        dialog.setOnKeyListener((d, key, event) -> {
            if (key != android.view.KeyEvent.KEYCODE_BACK) return false;
            if (event.getAction() == android.view.KeyEvent.ACTION_UP && !event.isCanceled()) close();
            return true;
        });
        fill();
        dialog.show();
        window.setLayout(-1, -1);
    }

    private MediaSends.Item current() { return items.get(at); }

    private void fill() {
        thumbs.removeAllViews();
        strip.clear();
        shelf.setVisibility(items.size() > 1 ? View.VISIBLE : View.GONE);
        for (int i = 0; items.size() > 1 && i < items.size(); i++) {
            int index = i;
            ImageView one = new ImageView(thumbs.getContext()) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            one.setScaleType(ImageView.ScaleType.CENTER_CROP);
            one.setBackgroundColor(FIELD);
            one.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, Outline outline) {
                    outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), dp(8));
                }
            });
            one.setClipToOutline(true);
            one.setContentDescription((i + 1) + " of " + items.size());
            one.setOnClickListener(v -> { at = index; refresh(); });
            LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(dp(STRIP_DP), dp(STRIP_DP));
            place.setMarginEnd(dp(8));
            thumbs.addView(one, place);
            strip.add(one);
        }
        refresh();
    }

    private void looked(MediaSends.Item item) {
        // Read too late to be looked at.
        if (closed && item.look != null) item.look = item.look.within(MediaSends.ROW_EDGE);
        if (closed || !items.contains(item)) return;
        refresh();
    }

    /** The photo came back from the editor. */
    void redrawn(MediaSends.Item item) {
        sends.redraw(item.draft, EDGE, made -> {
            if (closed || item.draft == null) return;
            MediaSends.Look look = new MediaSends.Look(item.draft.title, item.draft.type, 0, made);
            look.editable = true;
            look.clean = item.draft.clean || item.draft.changed();
            look.large = item.draft.edit == null || Math.max(item.draft.edit.width, item.draft.edit.height) > PhotoQuality.EDGE;
            look.edge = EDGE;
            item.look = look;
            refresh();
            host.changed();
        });
    }

    private void refresh() {
        MediaSends.Item item = current();
        MediaSends.Look look = item.look;
        if (asked != item) {
            // The one on show is read once more, large. The others wait for their turn.
            asked = item;
            large.remove(item);
            large.add(item);
            if (large.size() > LARGE) large.remove(0);
            if (item.draft != null) redrawn(item);
            else if (look == null || look.edge < EDGE) sends.look(item, EDGE, found -> looked(item));
        }
        for (MediaSends.Item each : items)
            if (each.look != null && !large.contains(each)) each.look = each.look.within(MediaSends.ROW_EDGE);
        Bitmap shown = look == null ? null : look.picture;
        picture.setImageBitmap(shown);
        boolean film = look != null && look.video(), still = look != null && look.mime.startsWith("image/");
        picture.setContentDescription(film ? "Video" : still ? "Photo" : null);
        words.setText(look == null || shown != null ? "" : look.title
                + (look.size > 0 ? "\n" + Formatter.formatFileSize(activity, look.size) : ""));
        String said = look == null ? "" : film && look.millis > 0 ? VoiceRecorder.elapsed(look.millis)
                : look.clean ? "" : WebChatTools.METADATA_WARNING;
        note.setText(said);
        note.setVisibility(said.isEmpty() ? View.GONE : View.VISIBLE);
        boolean one = items.size() == 1;
        toggle(hd, look != null && still && look.editable && look.large, item.hd, "HD quality");
        toggle(once, one && encrypted && !item.sticker && (film || still && look.editable), item.once, "View once");
        toggle(edit, still && look.editable, false, "Edit photo");
        toggle(remove, true, false, "Remove this one");
        boolean takes = false;
        for (MediaSends.Item each : items)
            takes |= !each.sticker && !each.once && (each.look == null || each.look.video()
                    || NativeSendFlow.File.supportsCaption(each.look.mime));
        caption.setVisibility(takes ? View.VISIBLE : View.INVISIBLE);
        for (int i = 0; i < strip.size(); i++) {
            MediaSends.Look small = items.get(i).look;
            strip.get(i).setImageBitmap(small == null ? null : small.picture);
            strip.get(i).setAlpha(i == at ? 1f : .5f);
            strip.get(i).setSelected(i == at);
        }
        if (at < strip.size()) {
            View now = strip.get(at);
            shelf.post(() -> now.requestRectangleOnScreen(new Rect(0, 0, now.getWidth(), now.getHeight()), false));
        }
    }

    private void toggle(TextView chip, boolean offered, boolean on, String said) {
        chip.setVisibility(offered ? View.VISIBLE : View.GONE);
        chip.setTextColor(on ? Color.BLACK : INK);
        chip.setBackground(pill(on ? Color.WHITE : FIELD));
        boolean switches = chip == hd || chip == once;
        chip.setContentDescription(switches ? said + (on ? ", on" : ", off") : said);
        chip.setPadding(dp(14), 0, dp(14), 0);
    }

    private void remove() {
        items.remove(at).close();
        host.changed();
        if (items.isEmpty()) { close(); return; }
        at = Math.min(at, items.size() - 1);
        fill();
    }

    private void send() {
        caption.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
        close();
        host.send();
    }

    private String words() { return caption == null ? "" : caption.getText().toString(); }

    void close() {
        // At once: the dismissal itself is told a moment later, when the words are already wanted.
        ended();
        if (dialog != null) dialog.dismiss();
    }

    private void ended() {
        if (closed) return;
        closed = true;
        // The row over the message box shows them small.
        for (MediaSends.Item each : items) if (each.look != null) each.look = each.look.within(MediaSends.ROW_EDGE);
        // Once the window has let go of its picture too.
        new android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(AwayMemory::collect, 3000);
        host.closed(words());
    }

    // ---- parts --------------------------------------------------------------------------------------

    private TextView chip(Context context, String label, Runnable press) {
        TextView view = button(context, label, null, 14, press);
        ViewGroup.MarginLayoutParams none = new ViewGroup.MarginLayoutParams(-2, -2);
        view.setLayoutParams(none);
        return view;
    }

    private TextView button(Context context, String label, String said, int size, Runnable press) {
        TextView view = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(label);
        view.setTextSize(size);
        view.setTextColor(INK);
        view.setGravity(Gravity.CENTER);
        view.setMinWidth(dp(48));
        view.setFocusable(true);
        if (said != null) view.setContentDescription(said);
        view.setBackground(new RippleDrawable(ColorStateList.valueOf(0x33FFFFFF), null, round(INK, 24)));
        view.setOnClickListener(v -> { if (!closed) press.run(); });
        return view;
    }

    private TextView text(Context context, int size, int color) {
        TextView view = new TextView(context);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    /** 32 dp high in its 48 dp target, with room between two. */
    private RippleDrawable pill(int color) {
        return new RippleDrawable(ColorStateList.valueOf(0x33808080),
                new InsetDrawable(round(color, 16), dp(4), dp(8), dp(4), dp(8)), null);
    }

    private GradientDrawable round(int color, int radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(radius));
        return shape;
    }

    private int dp(int value) { return ScreenParts.dp(activity, value); }
}
