package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.GridView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * Messenger's stickers beyond one's own: the packs of the account's tray, and a search. Both only read, and
 * each request is made by opening or tapping something, or by stopping typing in the search. Pictures are
 * kept in memory only. Choosing a sticker hands it to the host, which asks before anything is sent.
 */
final class StickerShelf {
    interface Host {
        /** The running session for this account, or 0. */
        long handle();
        /** The chosen sticker, with the picture shown for it. */
        void chosen(long sticker, Drawable preview);
    }

    private static final int EDGE_DP = 84;
    private static final int CACHE_BYTES = 4 * 1024 * 1024;
    private static final String NOTICE = "What you type here is sent to Messenger to search its stickers.";

    private final Activity activity;
    private final Palette palette;
    private final Host host;
    private final DataSaver saver;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService reads = Executors.newSingleThreadExecutor();
    private final ThreadPoolExecutor pictures = new ThreadPoolExecutor(2, 2, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(48), new ThreadPoolExecutor.AbortPolicy());
    private final LruCache<Long, Bitmap> cache = new LruCache<Long, Bitmap>(CACHE_BYTES) {
        @Override protected int sizeOf(Long key, Bitmap value) { return value.getAllocationByteCount(); }
    };
    /** Tapped while pictures were held back, being fetched, and fetched in vain. */
    private final Set<Long> tapped = new HashSet<>(), loading = new HashSet<>(), broken = new HashSet<>();
    private boolean closed;
    /** Redraws the list of packs as it is on screen now: an answer may come back to a list made anew. */
    private Runnable packsShown = () -> {};

    StickerShelf(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.host = host;
        saver = new DataSaver(activity);
        pictures.allowCoreThreadTimeOut(true);
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView line() {
        TextView line = new TextView(activity);
        line.setTextColor(palette.muted);
        line.setGravity(Gravity.CENTER);
        line.setPadding(dp(16), dp(8), dp(16), dp(8));
        line.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        return line;
    }

    private Button button(String label, Runnable tap) {
        Button button = new Button(activity);
        button.setText(label);
        button.setAllCaps(false);
        button.setStateListAnimator(null);
        button.setBackgroundColor(0);
        button.setTextColor(palette.legible(palette.link));
        button.setOnClickListener(view -> tap.run());
        return button;
    }

    /** One request for a list, on the worker. The answer comes back only while the shelf is open. */
    private void read(java.util.function.LongFunction<String[]> request, Consumer<String[]> answer) {
        long session = host.handle();
        if (session == 0) {
            answer.accept(null);
            return;
        }
        try {
            reads.execute(() -> {
                String[] lines = null;
                try { lines = request.apply(session); }
                catch (RuntimeException | LinkageError unavailable) { lines = null; }
                String[] found = lines;
                main.post(() -> {
                    if (!closed) answer.accept(session == host.handle() ? found : null);
                });
            });
        } catch (RejectedExecutionException shut) { answer.accept(null); }
    }

    /** The grid of one list of stickers. */
    private final class Grid {
        final StickerList list = new StickerList();
        final GridView view = new GridView(activity);
        final BaseAdapter adapter = new BaseAdapter() {
            @Override public int getCount() { return list.items.size(); }
            @Override public Object getItem(int i) { return list.items.get(i); }
            @Override public long getItemId(int i) { return list.items.get(i).id; }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                ImageView cell = (ImageView) recycled;
                if (cell == null) {
                    cell = new ImageView(activity);
                    cell.setLayoutParams(new GridView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(EDGE_DP)));
                    cell.setScaleType(ImageView.ScaleType.FIT_CENTER);
                    cell.setPadding(dp(4), dp(4), dp(4), dp(4));
                }
                bind(cell, list.items.get(i));
                return cell;
            }
        };

        Grid() {
            view.setColumnWidth(dp(EDGE_DP));
            view.setNumColumns(GridView.AUTO_FIT);
            view.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
            view.setPadding(dp(8), dp(4), dp(8), dp(8));
            view.setAdapter(adapter);
            view.setOnItemClickListener((parent, cell, index, id) -> {
                if (closed || index < 0 || index >= list.items.size()) return;
                long sticker = list.items.get(index).id;
                Bitmap held = cache.get(sticker);
                if (held != null) host.chosen(sticker, new BitmapDrawable(activity.getResources(), held));
                else {
                    // Held back, or failed: a tap fetches it. Sending takes a second tap, on the picture.
                    tapped.add(sticker);
                    broken.remove(sticker);
                    adapter.notifyDataSetChanged();
                }
            });
        }

        private void bind(ImageView cell, StickerList.Item item) {
            long sticker = item.id;
            String name = item.name.isEmpty() ? "Sticker" : "Sticker: " + item.name;
            Bitmap held = cache.get(sticker);
            if (held != null) {
                cell.setImageBitmap(held);
                cell.setContentDescription(name);
                return;
            }
            if (broken.contains(sticker)) {
                cell.setImageResource(android.R.drawable.ic_menu_report_image);
                cell.setContentDescription(name + ". Unavailable");
                return;
            }
            if (StickerList.waits(saver.sparing(), false, tapped.contains(sticker))) {
                cell.setImageDrawable(new LoadMark(palette.muted, dp(12)));
                cell.setContentDescription(name + ". " + LoadMark.WORDS);
                return;
            }
            cell.setImageResource(android.R.drawable.ic_menu_gallery);
            cell.setContentDescription(name + ". Loading");
            fetch(sticker);
        }

        private void fetch(long sticker) {
            long session = host.handle();
            if (closed || session == 0 || !loading.add(sticker)) return;
            int edge = StickerTray.gridEdge(dp(EDGE_DP));
            try {
                pictures.execute(() -> {
                    Bitmap decoded = null;
                    try {
                        byte[] data = NativeCatalog.stickerPictureNative(session, sticker);
                        if (data != null) decoded = WebChatTools.sample(data, edge);
                    } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { decoded = null; }
                    Bitmap made = decoded;
                    main.post(() -> {
                        loading.remove(sticker);
                        if (closed) return;
                        if (made != null) cache.put(sticker, made);
                        else broken.add(sticker);
                        adapter.notifyDataSetChanged();
                    });
                });
            } catch (RejectedExecutionException full) {
                // Bound again, and asked for again, when it next comes into view.
                loading.remove(sticker);
            }
        }
    }

    /** The packs of the account's tray; a tap on one shows its stickers. */
    View packs() {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        showPacks(column, new StickerList());
        return column;
    }

    private void showPacks(LinearLayout column, StickerList packs) {
        column.removeAllViews();
        TextView status = line();
        column.addView(status);
        ScrollView scroll = new ScrollView(activity);
        LinearLayout rows = new LinearLayout(activity);
        rows.setOrientation(LinearLayout.VERTICAL);
        scroll.addView(rows);
        column.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        Runnable[] fill = new Runnable[1];
        Consumer<Boolean> load = next -> {
            int ticket = packs.ask(next);
            if (ticket == 0) return;
            fill[0].run();
            read(session -> NativeCatalog.stickerTrayNative(session, next), lines -> {
                if (packs.answer(ticket, lines, true)) packsShown.run();
            });
        };
        fill[0] = () -> {
            rows.removeAllViews();
            for (StickerList.Item pack : packs.items) {
                Button open = button(pack.name.isEmpty() ? "Sticker pack" : pack.name,
                        () -> showPack(column, packs, pack));
                open.setTextColor(palette.ink);
                rows.addView(open, new LinearLayout.LayoutParams(-1, -2));
            }
            if (packs.more() && !packs.busy()) rows.addView(button("More packs", () -> load.accept(true)));
            if (packs.failed()) rows.addView(button("Try again", () -> load.accept(!packs.items.isEmpty())));
            status.setText(packs.busy() ? "Loading packs\u2026" : packs.failed() ? "Couldn\u2019t load sticker packs"
                    : packs.items.isEmpty() ? "No sticker packs" : "");
            status.setVisibility(status.getText().length() == 0 ? View.GONE : View.VISIBLE);
        };
        packsShown = fill[0];
        if (packs.items.isEmpty()) load.accept(false);
        fill[0].run();
    }

    private void showPack(LinearLayout column, StickerList packs, StickerList.Item pack) {
        column.removeAllViews();
        column.addView(button("\u2039 All packs", () -> showPacks(column, packs)),
                new LinearLayout.LayoutParams(-2, -2));
        TextView status = line();
        column.addView(status);
        Grid grid = new Grid();
        column.addView(grid.view, new LinearLayout.LayoutParams(-1, 0, 1));
        Button further = button("More stickers", () -> {});
        column.addView(further, new LinearLayout.LayoutParams(-1, -2));
        Runnable[] fill = new Runnable[1];
        Consumer<Boolean> load = next -> {
            int ticket = grid.list.ask(next);
            if (ticket == 0) return;
            fill[0].run();
            read(session -> NativeCatalog.stickerPackNative(session, pack.id, next), lines -> {
                if (grid.list.answer(ticket, lines, true)) fill[0].run();
            });
        };
        fill[0] = () -> {
            StickerList list = grid.list;
            status.setText(list.busy() ? "Loading stickers\u2026" : list.failed() ? "Couldn\u2019t load stickers"
                    : list.items.isEmpty() ? "No stickers in this pack" : "");
            status.setVisibility(status.getText().length() == 0 ? View.GONE : View.VISIBLE);
            further.setText(list.failed() ? "Try again" : "More stickers");
            further.setVisibility(!list.busy() && (list.more() || list.failed()) ? View.VISIBLE : View.GONE);
            grid.adapter.notifyDataSetChanged();
        };
        further.setOnClickListener(view -> load.accept(!grid.list.items.isEmpty()));
        load.accept(false);
    }

    /** The search, in a window of its own: a field inside the panel would close it under the keyboard. */
    Dialog search(Runnable dismissed) {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(dp(16), dp(12), dp(16), 0);
        SharedPreferences told = activity.getSharedPreferences("sticker-search", Context.MODE_PRIVATE);
        if (!told.getBoolean("told", false)) {
            TextView notice = line();
            notice.setText(NOTICE);
            column.addView(notice);
            told.edit().putBoolean("told", true).apply();
        }
        EditText field = new EditText(activity);
        field.setHint("Search stickers");
        field.setSingleLine(true);
        field.setInputType(InputType.TYPE_CLASS_TEXT);
        field.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        field.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(100) });
        ScreenParts.searchBox(column, field, palette, 0);
        TextView status = line();
        status.setVisibility(View.GONE);
        column.addView(status);
        Grid grid = new Grid();
        column.addView(grid.view, new LinearLayout.LayoutParams(-1,
                activity.getResources().getDisplayMetrics().heightPixels / 3));
        SearchPause[] pause = new SearchPause[1];
        pause[0] = new SearchPause(new SearchPause.Clock() {
            @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
            @Override public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, words -> {
            // Newer words replace a search still out, and its answer is then dropped.
            grid.list.reset();
            int ticket = grid.list.ask(false);
            grid.adapter.notifyDataSetChanged();
            status.setText("Searching\u2026");
            status.setVisibility(View.VISIBLE);
            read(session -> NativeCatalog.searchStickersNative(session, words), lines -> {
                if (!grid.list.answer(ticket, lines, false)) return;
                if (grid.list.failed()) pause[0].failed(words);
                status.setText(grid.list.failed() ? "Couldn\u2019t search stickers"
                        : grid.list.items.isEmpty() ? "No stickers found" : "");
                status.setVisibility(status.getText().length() == 0 ? View.GONE : View.VISIBLE);
                grid.adapter.notifyDataSetChanged();
            });
        });
        field.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence text, int start, int before, int count) {
                pause[0].typed(text.toString());
            }
            @Override public void afterTextChanged(Editable text) {}
        });
        field.setOnEditorActionListener((view, action, event) -> {
            pause[0].submitted(field.getText().toString());
            return true;
        });
        AlertDialog window = new ChatQuestion(activity).setView(column).setNegativeButton("Close", null).create();
        window.setOnDismissListener(d -> {
            pause[0].close();
            dismissed.run();
        });
        window.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE
                | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        field.requestFocus();
        return window;
    }

    /** Drops the pictures and whatever is still on its way. */
    void close() {
        closed = true;
        reads.shutdownNow();
        pictures.shutdownNow();
        cache.evictAll();
    }
}
