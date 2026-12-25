package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Consumer;

/**
 * The panel's search, as Messenger has it: one field over the whole screen, and a row each of emoji, stickers
 * and GIFs. Emoji are found on the phone at every letter; the other two are asked for once typing stops.
 */
final class MediaSearch {
    private static final int MOST_EMOJI = 80;

    /** One row of what was found. */
    interface Row {
        View view();
        /** Looks for other words; none, for what stands there before anything is typed. */
        void ask(String words);
        boolean busy();
        boolean failed();
        boolean empty();
    }

    /** Makes a row that calls back whenever what it holds has changed. */
    interface Rows { Row make(Runnable changed); }

    private final Activity activity;
    private final Palette palette;
    private final List<String> recents;
    private final Consumer<String> chosen;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final LinearLayout emoji;
    private final TextView emojiTitle, status;
    private boolean closed;
    private int typed;

    private MediaSearch(Activity activity, Palette palette, List<String> recents, Consumer<String> chosen) {
        this.activity = activity;
        this.palette = palette;
        this.recents = recents;
        this.chosen = chosen;
        emoji = new LinearLayout(activity);
        emojiTitle = title("Emojis");
        status = ScreenParts.text(activity, "", 14, palette.muted);
    }

    /**
     * The search window, not yet shown.
     *
     * @param stickers makes the row of stickers, or null where none can be sent; {@code gifs} the same
     * @param closing runs once when the window goes away
     */
    static Dialog build(Activity activity, Palette palette, List<String> recents, Rows stickers, Rows gifs,
            Consumer<String> chosen, Runnable closing) {
        return new MediaSearch(activity, palette, recents, chosen).create(stickers, gifs, closing);
    }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private TextView title(String words) {
        TextView title = ScreenParts.sectionHeading(activity, words, palette.muted);
        title.setPadding(dp(16), dp(16), dp(16), dp(8));
        return title;
    }

    private Dialog create(Rows stickers, Rows gifs, Runnable closing) {
        Dialog dialog = FullScreen.dialog(activity, palette);
        TextView back = ScreenParts.backButton(activity, dialog::dismiss);
        back.setTextColor(palette.link);
        EditText field = new EditText(activity);
        field.setHint(gifs == null ? "Search emoji" : GifPicker.HINT);
        field.setSingleLine(true);
        field.setSaveEnabled(false);
        field.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        field.setInputType(InputType.TYPE_CLASS_TEXT);
        field.setImeOptions(EditorInfo.IME_ACTION_SEARCH | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        field.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(64) });
        ScreenParts.capsule(field, palette);
        LinearLayout column = FullScreen.frame(activity, dialog, palette, back, field);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        ((LinearLayout.LayoutParams) field.getLayoutParams()).setMarginEnd(dp(12));

        LinearLayout found = new LinearLayout(activity);
        found.setOrientation(LinearLayout.VERTICAL);
        found.setPadding(0, 0, 0, dp(24));
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(found);
        column.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        found.addView(emojiTitle);
        HorizontalScrollView sideways = new HorizontalScrollView(activity);
        sideways.setHorizontalScrollBarEnabled(false);
        emoji.setPadding(dp(8), 0, dp(8), 0);
        sideways.addView(emoji);
        found.addView(sideways);
        Row[] rows = new Row[2];
        TextView[] titles = {title("Stickers"), title("GIFs")};
        Runnable show = () -> {
            boolean any = emoji.getChildCount() > 0, busy = false, failed = false;
            for (int i = 0; i < rows.length; i++) {
                if (rows[i] == null) continue;
                boolean full = !rows[i].empty();
                titles[i].setVisibility(full ? View.VISIBLE : View.GONE);
                rows[i].view().setVisibility(full ? View.VISIBLE : View.GONE);
                any |= full;
                busy |= rows[i].busy();
                failed |= rows[i].failed();
            }
            String words = any || busy || field.length() == 0 ? "" : failed ? "Couldn\u2019t search" : "No results found";
            if (!words.contentEquals(status.getText())) status.setText(words);
        };
        Rows[] makers = {stickers, gifs};
        for (int i = 0; i < rows.length; i++) {
            if (makers[i] == null) continue;
            rows[i] = makers[i].make(show);
            found.addView(titles[i]);
            found.addView(rows[i].view());
        }
        status.setGravity(Gravity.CENTER);
        status.setPadding(dp(16), dp(24), dp(16), dp(24));
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        found.addView(status, new LinearLayout.LayoutParams(-1, -2));

        Consumer<String> ask = words -> { for (Row row : rows) if (row != null) row.ask(words); };
        SearchPause pause = new SearchPause(new SearchPause.Clock() {
            @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
            @Override public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, ask);
        field.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence text, int start, int before, int count) {}
            @Override public void afterTextChanged(Editable text) {
                String words = text.toString().trim();
                pause.typed(words);
                emoji(words, show);
                if (words.isEmpty()) {
                    // Back to what stood there first, and the same words may be searched again.
                    pause.forget();
                    ask.accept("");
                }
            }
        });
        field.setOnEditorActionListener((view, action, event) -> {
            pause.submitted(field.getText().toString());
            return true;
        });
        dialog.setOnDismissListener(gone -> {
            closed = true;
            pause.close();
            worker.shutdownNow();
            closing.run();
        });
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE
                | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        field.requestFocus();
        fill(recents.toArray(new String[0]));
        ask.accept("");
        show.run();
        return dialog;
    }

    private void emoji(String words, Runnable show) {
        int turn = ++typed;
        if (words.isEmpty()) {
            fill(recents.toArray(new String[0]));
            show.run();
            return;
        }
        worker.execute(() -> {
            String[] matches = EmojiGlyphs.only(EmojiSearch.matches(words));
            main.post(() -> {
                if (closed || turn != typed) return;
                fill(matches);
                show.run();
            });
        });
    }

    private void fill(String[] found) {
        emoji.removeAllViews();
        ((HorizontalScrollView) emoji.getParent()).scrollTo(0, 0);
        emojiTitle.setVisibility(found.length == 0 ? View.GONE : View.VISIBLE);
        for (int i = 0; i < found.length && i < MOST_EMOJI; i++) {
            String one = found[i];
            TextView cell = new TextView(activity) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            cell.setText(one);
            cell.setTextSize(30);
            cell.setTextColor(palette.ink);
            cell.setGravity(Gravity.CENTER);
            cell.setIncludeFontPadding(false);
            PressMark.round(cell, palette);
            cell.setOnClickListener(view -> chosen.accept(one));
            String[] tones = EmojiSearch.variants(one);
            if (tones != null) cell.setOnLongClickListener(view -> {
                TonePopup.show(activity, view, tones, palette, chosen);
                return true;
            });
            emoji.addView(cell, new LinearLayout.LayoutParams(dp(56), dp(56)));
        }
    }
}
