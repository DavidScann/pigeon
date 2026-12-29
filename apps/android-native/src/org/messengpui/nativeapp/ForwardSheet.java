package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import android.widget.Toast;
import java.io.File;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * The full-screen list for Forward and for sharing into the app: the saved chats, a search, and a Send button for each. What is pressed keeps
 * going when the sheet is closed. Names, queries and content are never logged or saved by this screen.
 */
final class ForwardSheet {
    private static final int PAGE = 50;
    private static final long TICK_MS = 300, TYPING_MS = 200;
    /** The longest a message waits for the card of its link. */
    private static final long CARD_MS = 4_000;

    private final Activity activity;
    private final String account, path;
    private final Palette palette;
    private final BiConsumer<TextView, String> avatar;
    private final String title;
    private final CharSequence label;
    private final Bitmap picture;
    private final Runnable closed, release;
    private final int count;
    private final ForwardFlow flow;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final List<NativeInbox.Message> chats = new ArrayList<>();
    private final Set<String> pressed = new HashSet<>();
    private final Runnable tick = this::tick, look = () -> load(null);
    private Dialog dialog;
    /** The chat picked in Android's share sheet, listed first. */
    private NativeInbox.Message first;
    private EditText query;
    private EditText caption;
    private String warning;
    private TextView status;
    private BaseAdapter adapter;
    private String cursor;
    private long asked;
    private boolean loading, hidden, ticking;
    private volatile boolean released;
    /** The card of the shared link, and whether waiting for it is over. */
    private LinkDraft.Card card;
    private volatile boolean looked;

    /**
     * {@code from} is the message forwarded, or null. {@code text} or {@code count} {@code files} are what to send. {@code closed} runs when the person leaves the list;
     * {@code release} runs once, when what was pressed has ended too.
     */
    ForwardSheet(Activity activity, String account, Palette palette, BiConsumer<TextView, String> avatar,
            NativeSendFlow.Sender sender, ForwardFlow.Original from, CharSequence label, Bitmap picture, String text,
            ForwardFlow.Files files, int count, String initialCaption, Runnable closed, Runnable release) {
        this.count = count;
        this.title = ForwardFlow.Original.title(from);
        this.closed = closed;
        this.activity = activity;
        this.account = account;
        this.palette = palette;
        this.avatar = avatar;
        this.label = label;
        this.picture = picture;
        this.release = release;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
        this.flow = new ForwardFlow(sender, from, text, files, count, this::changed);
        // What another app shared is mostly a link. One of our messages is passed on as it is.
        String link = from == null ? LinkDraft.first(text) : null;
        if (link != null) flow.cards = answer -> card(link, answer);
        if (initialCaption != null) caption = captionField(activity, palette, initialCaption);
    }

    /** Hands over the link's card as far as it is known when its site has answered, or has taken too long. */
    private void card(String link, Consumer<LinkDraft.Card> answer) {
        if (looked) {
            answer.accept(card);
            return;
        }
        Runnable ready = () -> {
            looked = true;
            answer.accept(card);
        };
        main.postDelayed(ready, CARD_MS);
        NativeLinks.load(link, true, () -> !released && !looked, found -> main.post(() -> card = found), () -> main.post(() -> {
            main.removeCallbacks(ready);
            if (!looked) ready.run();
        }));
    }

    static EditText captionField(Activity activity, Palette palette, String initial) {
        EditText field = new EditText(activity);
        field.setHint("Add a caption");
        field.setContentDescription("Attachment caption");
        field.setSaveEnabled(false);
        field.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        field.setMaxLines(3);
        field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        if (palette != null) {
            field.setTextColor(palette.ink);
            field.setHintTextColor(palette.muted);
        }
        field.setText(initial);
        return field;
    }

    static String captionText(EditText field) {
        if (field == null) return "";
        String text = ShareInput.caption(field.getText());
        if (text == null) {
            field.setError("Please shorten or correct this caption.");
            field.requestFocus();
        }
        return text;
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView text(CharSequence value, int size, int color) {
        TextView view = new TextView(activity);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return ScreenParts.fromStart(view);
    }

    /** Call before {@link #show}. Picking a chat sends nothing: its Send button still has to be pressed. */
    void first(NativeInbox.Message chat) { first = chat; }

    /** Call before {@link #show}: what to say above the list about the files, or null. */
    void warn(String line) { warning = line; }

    void show() {
        dialog = new Dialog(activity, palette.dark ? android.R.style.Theme_Material_NoActionBar
                : android.R.style.Theme_Material_Light_NoActionBar);
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setBackgroundColor(palette.background);

        LinearLayout header = new LinearLayout(activity);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView close = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        close.setText("✕");
        close.setTextSize(20);
        close.setTextColor(palette.link);
        close.setGravity(Gravity.CENTER);
        close.setContentDescription("Close " + title);
        close.setFocusable(true);
        close.setOnClickListener(v -> dismiss());
        header.addView(close, new LinearLayout.LayoutParams(dp(56), dp(64)));
        TextView heading = text(title, 22, palette.ink);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        header.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        column.addView(header);

        LinearLayout content = new LinearLayout(activity);
        content.setGravity(Gravity.CENTER_VERTICAL);
        content.setPadding(dp(16), dp(4), dp(16), dp(8));
        if (picture != null) {
            ImageView image = new ImageView(activity);
            image.setScaleType(ImageView.ScaleType.CENTER_CROP);
            image.setImageBitmap(picture);
            image.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams square = new LinearLayout.LayoutParams(dp(48), dp(48));
            square.setMarginEnd(dp(12));
            content.addView(image, square);
        }
        TextView what = text(label, 14, palette.secondary);
        what.setMaxLines(2);
        what.setEllipsize(TextUtils.TruncateAt.END);
        content.addView(what, new LinearLayout.LayoutParams(0, -2, 1));
        column.addView(content);
        if (warning != null) {
            TextView note = text(warning, 14, palette.danger);
            note.setPadding(dp(16), 0, dp(16), dp(8));
            column.addView(note, new LinearLayout.LayoutParams(-1, -2));
        }
        if (caption != null) {
            caption.setPadding(dp(16), dp(8), dp(16), dp(8));
            column.addView(caption, new LinearLayout.LayoutParams(-1, -2));
        }

        query = new EditText(activity);
        query.setSingleLine(true);
        query.setHint("Search");
        query.setContentDescription("Search chats");
        query.setSaveEnabled(false);
        query.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        query.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        query.setImeOptions(EditorInfo.IME_ACTION_DONE);
        query.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(64) });
        query.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable value) {
                main.removeCallbacks(look);
                main.postDelayed(look, TYPING_MS);
            }
        });
        ScreenParts.searchBox(column, query, palette, 16);

        status = text("", 14, palette.muted);
        status.setPadding(dp(16), dp(8), dp(16), dp(8));
        status.setVisibility(View.GONE);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        column.addView(status, new LinearLayout.LayoutParams(-1, -2));

        adapter = new BaseAdapter() {
            @Override public int getCount() { return chats.size(); }
            @Override public Object getItem(int i) { return chats.get(i); }
            @Override public long getItemId(int i) { return i; }
            @Override public boolean areAllItemsEnabled() { return false; }
            @Override public boolean isEnabled(int i) { return false; }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                if (cursor != null && i >= chats.size() - 12) main.post(() -> { if (cursor != null) load(cursor); });
                return row(chats.get(i), (LinearLayout) recycled);
            }
        };
        ListView list = new ListView(activity);
        list.setDivider(null);
        list.setItemsCanFocus(true);
        list.setAdapter(adapter);
        column.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));

        dialog.setContentView(column);
        dialog.setOnDismissListener(d -> hidden());
        Window window = dialog.getWindow();
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN);
        FullScreen.apply(window, palette);
        AttachSheet.rises(window);
        dialog.show();
        window.setLayout(-1, -1);
        load(null);
    }

    private View row(NativeInbox.Message chat, LinearLayout row) {
        if (row == null) {
            row = new LinearLayout(activity);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(dp(16), dp(8), dp(12), dp(8));
            row.setMinimumHeight(dp(56));
            TextView circle = text("", 14, palette.ink);
            circle.setGravity(Gravity.CENTER);
            circle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            circle.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, Outline outline) {
                    outline.setOval(0, 0, view.getWidth(), view.getHeight());
                }
            });
            circle.setClipToOutline(true);
            row.addView(circle, new LinearLayout.LayoutParams(dp(40), dp(40)));
            LinearLayout words = new LinearLayout(activity);
            words.setOrientation(LinearLayout.VERTICAL);
            words.setPaddingRelative(dp(16), 0, dp(8), 0);
            TextView name = text("", 16, palette.ink);
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.END);
            words.addView(name);
            words.addView(text("", 14, palette.muted));
            row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
            Button send = new Button(activity, null, android.R.attr.borderlessButtonStyle);
            send.setAllCaps(false);
            send.setMinHeight(dp(48));
            send.setMinWidth(dp(76));
            send.setPadding(dp(16), 0, dp(16), 0);
            row.addView(send, new LinearLayout.LayoutParams(-2, -2));
        }
        String thread = chat.threadId, name = NativeWebInbox.title(chat), line = flow.line(thread);
        ForwardFlow.State state = flow.state(thread);
        TextView circle = (TextView) row.getChildAt(0);
        InitialDrawable.fill(circle, thread, name);
        avatar.accept(circle, thread);
        LinearLayout words = (LinearLayout) row.getChildAt(1);
        ((TextView) words.getChildAt(0)).setText(name);
        TextView under = (TextView) words.getChildAt(1);
        // The button already says these two, except which of several files is on its way.
        boolean plainly = state == ForwardFlow.State.SENT
                || state == ForwardFlow.State.SENDING && count == 1 && !flow.progressing(thread);
        String detail = !line.isEmpty() && !plainly ? line : chat.encrypted ? "" : "Not end-to-end encrypted";
        boolean chosen = first != null && first.threadId.equals(thread);
        if (chosen) detail = detail.isEmpty() ? "Chosen in Share" : "Chosen in Share · " + detail;
        row.setBackgroundColor(chosen ? palette.surface : palette.background);
        under.setText(detail);
        under.setVisibility(detail.isEmpty() ? View.GONE : View.VISIBLE);
        under.setTextColor(state == ForwardFlow.State.FAILED || state == ForwardFlow.State.REFUSED
                || state == ForwardFlow.State.UNKNOWN ? palette.danger : palette.muted);
        Button send = (Button) row.getChildAt(2);
        boolean ready = state == ForwardFlow.State.READY || state == ForwardFlow.State.FAILED;
        send.setText(button(state));
        send.setEnabled(ready);
        send.setTextColor(ready ? palette.link : palette.muted);
        send.setBackground(ready ? pill() : null);
        send.setContentDescription(button(state) + ", " + name);
        send.setOnClickListener(v -> {
            if (hidden || MessengerSyncState.signingOut || !flow.press(thread, captionText(caption))) return;
            pressed.add(thread);
            startTicking();
        });
        return row;
    }

    /** A rounded button, 36 dp high inside a 48 dp touch target. */
    private Drawable pill() {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(palette.chip);
        shape.setCornerRadius(dp(18));
        return new RippleDrawable(ColorStateList.valueOf(palette.divider), new InsetDrawable(shape, 0, dp(6), 0, dp(6)), null);
    }

    private static String button(ForwardFlow.State state) {
        switch (state) {
            case READY: return "Send";
            case FAILED: return "Try again";
            case SENT: return "Sent";
            case WAITING: case SENDING: return "Sending…";
            case UNKNOWN: return "Not confirmed";
            default: return "Not sent";
        }
    }

    private void changed() {
        if (!hidden && adapter != null) adapter.notifyDataSetChanged();
    }

    private void startTicking() {
        if (ticking || !flow.busy()) return;
        ticking = true;
        main.postDelayed(tick, TICK_MS);
    }

    private void tick() {
        ticking = false;
        if (released) return;
        flow.refresh();
        if (flow.busy()) startTicking();
        else if (hidden) finish();
    }

    /** Reads the first page for the current search, or the next page after {@code after}. */
    private void load(String after) {
        if (hidden || after != null && loading) return;
        String words = query.getText().toString().trim();
        boolean searching = NativeInboxController.hasQueryText(words);
        long mine = ++asked;
        loading = true;
        Future<NativeInbox.Page> read = searching ? NativeInbox.searchChats(path, account, words, after, PAGE)
                : NativeInbox.readThreadMetas(path, account, after, PAGE);
        try {
            worker.execute(() -> {
                NativeInbox.Page page;
                try { page = read.get(); }
                catch (InterruptedException closing) { return; }
                catch (Exception failed) { page = null; }
                NativeInbox.Page result = page;
                main.post(() -> { if (!hidden && mine == asked) loaded(result, after, searching); });
            });
        } catch (RejectedExecutionException closing) {
            // The sheet is gone.
        }
    }

    private void loaded(NativeInbox.Page page, String after, boolean searching) {
        loading = false;
        boolean failed = page == null || !page.isSuccess();
        if (after == null) chats.clear();
        cursor = failed ? null : page.nextCursor;
        if (!failed) {
            Set<String> shown = new HashSet<>();
            for (NativeInbox.Message chat : chats) shown.add(chat.threadId);
            for (NativeInbox.Message chat : page.messages) if (shown.add(chat.threadId)) chats.add(chat);
        }
        if (first != null && after == null && !searching) {
            NativeInbox.Message top = first;
            for (int i = 0; i < chats.size(); i++)
                if (chats.get(i).threadId.equals(first.threadId)) { top = chats.remove(i); break; }
            chats.add(0, top);
        }
        String line = failed ? "Couldn\u2019t load chats" : !chats.isEmpty() ? "" : searching ? "No chats found" : "No chats yet";
        status.setText(line);
        status.setVisibility(line.isEmpty() ? View.GONE : View.VISIBLE);
        adapter.notifyDataSetChanged();
    }

    /** Closes the sheet. Chats already pressed are still sent to. */
    void dismiss() { if (dialog != null) dialog.dismiss(); }

    boolean open() { return dialog != null && !hidden; }

    private void hidden() {
        if (hidden) return;
        hidden = true;
        main.removeCallbacks(look);
        worker.shutdownNow();
        closed.run();
        if (!flow.busy()) finish();
    }

    /** Everything pressed has ended. Someone who has left the sheet is told what did not arrive. */
    private void finish() {
        if (released) return;
        int missed = 0, unknown = 0;
        for (String thread : pressed) {
            ForwardFlow.State state = flow.state(thread);
            if (state == ForwardFlow.State.UNKNOWN) unknown++;
            else if (state != ForwardFlow.State.SENT) missed++;
        }
        close();
        if (missed > 0) sayMissed(missed);
        else if (unknown > 0) say("Not confirmed in every chat. Check your phone.");
    }

    private void sayMissed(int chats) {
        say((count == 1 ? "Not sent to " : "Not everything was sent to ") + (chats == 1 ? "one chat" : chats + " chats"));
    }

    private void say(String line) { Toast.makeText(activity.getApplicationContext(), line, Toast.LENGTH_LONG).show(); }

    /** Ends everything now, because the screen underneath is going away. */
    void close() {
        if (released) return;
        released = true;
        main.removeCallbacks(tick);
        int dropped = flow.close();
        if (dropped > 0) sayMissed(dropped);
        hidden = true;
        main.removeCallbacks(look);
        worker.shutdownNow();
        release.run();
        if (dialog != null) dialog.dismiss();
    }
}
