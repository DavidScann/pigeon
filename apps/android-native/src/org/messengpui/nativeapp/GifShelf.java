package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.drawable.AnimatedImageDrawable;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.ImageDecoder;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.Log;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.GridView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.IOException;
import java.nio.ByteBuffer;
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
 * The composer's GIF search: a field ("Search GIPHY"), a grid of two columns of moving previews, and GIPHY's
 * attribution. Searching only reads, and each request is made by opening the window, by submitting, or by
 * stopping typing. Previews are held in memory only; with the network spared they wait for a tap and then show
 * a still frame, as stickers do. Choosing a GIF hands it to the host, which asks before anything is sent.
 */
final class GifShelf {
    interface Host {
        /** The running session for this account, or 0. */
        long handle();
        /** The chosen GIF and the bytes of the preview shown for it. */
        void chosen(long gif, byte[] preview);
    }

    private static final int HEIGHT_DP = 112;
    private static final int GAP_DP = 4;
    /** Previews are decoded no larger than this on a side. */
    private static final int EDGE_PX = 360;
    private static final int CACHE_BYTES = 8 * 1024 * 1024;
    private static final int MOVING_CELLS = 30;

    private final Activity activity;
    private final Palette palette;
    private final Host host;
    private final DataSaver saver;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService reads = Executors.newSingleThreadExecutor();
    private final ThreadPoolExecutor pictures = new ThreadPoolExecutor(2, 2, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(48), new ThreadPoolExecutor.AbortPolicy());
    private final LruCache<Long, byte[]> files = new LruCache<Long, byte[]>(CACHE_BYTES) {
        @Override protected int sizeOf(Long key, byte[] value) { return value.length; }
    };
    private final LruCache<Long, Drawable> shown = new LruCache<>(MOVING_CELLS);
    /** Tapped while previews were held back, being fetched, and fetched in vain. */
    private final Set<Long> tapped = new HashSet<>(), loading = new HashSet<>(), broken = new HashSet<>();
    private final Set<Long> seen = new HashSet<>();
    private boolean closed;

    GifShelf(Activity activity, Palette palette, Host host) {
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
                String why = "";
                try {
                    lines = request.apply(session);
                    if (lines == null) {
                        String[] kind = NativeCatalog.gifWhyNative(session);
                        why = kind != null && kind.length > 0 ? kind[0] : "";
                    }
                } catch (RuntimeException | LinkageError unavailable) { lines = null; }
                String[] found = lines;
                String reason = why;
                main.post(() -> {
                    if (closed) return;
                    boolean current = session == host.handle();
                    Log.i(GifPicker.LOG_TAG, GifPicker.searchLine(lastTrending, found == null ? 0 : found.length,
                            found == null || !current, reason));
                    answer.accept(current ? found : null);
                });
            });
        } catch (RejectedExecutionException shut) { answer.accept(null); }
    }

    /** Whether the list asked for last is the trending one; read on the main thread, for the log. */
    private boolean lastTrending;

    /** A preview's drawable: moving where the network is not spared, else its first frame. */
    static Drawable drawable(Context context, byte[] data, int edge, boolean still) {
        try {
            if (!still && Build.VERSION.SDK_INT >= 28) {
                Drawable moving = Moving.decode(data, edge);
                if (moving != null) return moving;
            }
        } catch (IOException | RuntimeException | OutOfMemoryError unreadable) { /* a still one, then */ }
        Bitmap bitmap = WebChatTools.sample(data, edge);
        return bitmap == null ? null : new BitmapDrawable(context.getResources(), bitmap);
    }

    // Keeps references to newer framework classes out of the API 26 path.
    private static final class Moving {
        static Drawable decode(byte[] data, int edge) throws IOException {
            Drawable decoded = ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(data)),
                    (decoder, info, source) -> {
                        int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                        if (width > 32768 || height > 32768) throw new IllegalArgumentException();
                        int largest = Math.max(width, height);
                        if (largest > edge) decoder.setTargetSampleSize((largest + edge - 1) / edge);
                    });
            if (decoded instanceof AnimatedImageDrawable)
                ((AnimatedImageDrawable) decoded).setRepeatCount(AnimatedImageDrawable.REPEAT_INFINITE);
            return decoded;
        }
    }

    private void play(Drawable drawable) {
        if (drawable instanceof AnimatedImageDrawable) ((AnimatedImageDrawable) drawable).start();
    }

    /** The grid of one list of GIFs. */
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
                    cell.setLayoutParams(new GridView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(HEIGHT_DP)));
                    cell.setScaleType(ImageView.ScaleType.FIT_CENTER);
                    cell.setBackgroundColor(palette.surface);
                }
                bind(cell, list.items.get(i));
                return cell;
            }
        };

        Grid() {
            view.setNumColumns(GifPicker.COLUMNS);
            view.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
            view.setHorizontalSpacing(dp(GAP_DP));
            view.setVerticalSpacing(dp(GAP_DP));
            view.setPadding(dp(4), dp(4), dp(4), dp(4));
            view.setAdapter(adapter);
            view.setOnItemClickListener((parent, cell, index, id) -> {
                if (closed || index < 0 || index >= list.items.size()) return;
                long gif = list.items.get(index).id;
                byte[] held = files.get(gif);
                if (held != null) host.chosen(gif, held);
                else {
                    // Held back, or failed: a tap fetches it. Sending takes a second tap, on the picture.
                    tapped.add(gif);
                    broken.remove(gif);
                    adapter.notifyDataSetChanged();
                }
            });
        }

        private void bind(ImageView cell, StickerList.Item item) {
            long gif = item.id;
            String name = GifPicker.label(item.name);
            Drawable held = shown.get(gif);
            if (held != null) {
                cell.setImageDrawable(held);
                cell.setContentDescription(name);
                if (!saver.sparing()) play(held);
                return;
            }
            if (files.get(gif) != null) {
                // Its bytes are here and its picture was let go: made again, without asking the network.
                cell.setImageResource(android.R.drawable.ic_menu_gallery);
                cell.setContentDescription(name + ". Loading");
                decode(gif);
                return;
            }
            if (broken.contains(gif)) {
                cell.setImageResource(android.R.drawable.ic_menu_report_image);
                cell.setContentDescription(name + ". Unavailable");
                return;
            }
            if (GifPicker.waits(saver.sparing(), false, tapped.contains(gif))) {
                cell.setImageDrawable(new LoadMark(palette.muted, dp(12)));
                cell.setContentDescription(name + ". " + LoadMark.WORDS);
                return;
            }
            cell.setImageResource(android.R.drawable.ic_menu_gallery);
            cell.setContentDescription(name + ". Loading");
            fetch(gif);
        }

        private void fetch(long gif) {
            long session = host.handle();
            if (closed || session == 0 || !loading.add(gif)) return;
            try {
                pictures.execute(() -> {
                    byte[] data = null;
                    Drawable made = null;
                    try {
                        data = NativeCatalog.gifPreviewNative(session, gif);
                        if (data != null) made = GifShelf.drawable(activity, data, EDGE_PX, saver.sparing());
                    } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { made = null; }
                    byte[] bytes = data;
                    Drawable picture = made;
                    main.post(() -> {
                        loading.remove(gif);
                        if (closed) return;
                        if (picture != null && bytes != null) {
                            files.put(gif, bytes);
                            shown.put(gif, picture);
                            seen.add(gif);
                        } else broken.add(gif);
                        adapter.notifyDataSetChanged();
                    });
                });
            } catch (RejectedExecutionException full) {
                // Bound again, and asked for again, when it next comes into view.
                loading.remove(gif);
            }
        }

        /** Makes the picture again from bytes that are still held. */
        private void decode(long gif) {
            byte[] bytes = files.get(gif);
            if (closed || bytes == null || !loading.add(gif)) return;
            try {
                pictures.execute(() -> {
                    Drawable made = null;
                    try { made = GifShelf.drawable(activity, bytes, EDGE_PX, saver.sparing()); }
                    catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { made = null; }
                    Drawable picture = made;
                    main.post(() -> {
                        loading.remove(gif);
                        if (closed) return;
                        if (picture != null) shown.put(gif, picture);
                        else { files.remove(gif); broken.add(gif); }
                        adapter.notifyDataSetChanged();
                    });
                });
            } catch (RejectedExecutionException full) {
                loading.remove(gif);
            }
        }
    }

    /** The search, in a window of its own: a field inside the panel would close it under the keyboard. */
    Dialog search(Runnable dismissed) {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(dp(16), dp(12), dp(16), 0);
        SharedPreferences told = activity.getSharedPreferences("gif-search", Context.MODE_PRIVATE);
        if (!told.getBoolean("told", false)) {
            TextView notice = line();
            notice.setText(GifPicker.NOTICE);
            column.addView(notice);
            told.edit().putBoolean("told", true).apply();
        }
        EditText field = new EditText(activity);
        field.setHint(GifPicker.HINT);
        field.setContentDescription(GifPicker.HINT);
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
                activity.getResources().getDisplayMetrics().heightPixels * 2 / 5));
        TextView attribution = line();
        attribution.setText(GifPicker.ATTRIBUTION);
        attribution.setTextSize(12);
        column.addView(attribution);
        SearchPause[] pause = new SearchPause[1];
        String[] current = {null};
        Consumer<String> ask = words -> {
            // Newer words replace a search still out, and its answer is then dropped.
            boolean trending = GifPicker.trending(words);
            current[0] = trending ? "" : words;
            lastTrending = trending;
            grid.list.reset();
            int ticket = grid.list.ask(false);
            grid.adapter.notifyDataSetChanged();
            showStatus(status, GifPicker.status(true, false, false, trending));
            read(session -> NativeCatalog.searchGifsNative(session, trending ? "" : words), lines -> {
                if (!grid.list.answer(ticket, lines, false)) return;
                if (grid.list.failed() && !trending) pause[0].failed(words);
                showStatus(status, GifPicker.status(false, grid.list.failed(), grid.list.items.isEmpty(), trending));
                grid.adapter.notifyDataSetChanged();
            });
        };
        pause[0] = new SearchPause(new SearchPause.Clock() {
            @Override public void later(Runnable task, long delay) { main.postDelayed(task, delay); }
            @Override public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, ask);
        field.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence text, int start, int before, int count) {
                String words = text.toString();
                if (GifPicker.trending(words)) {
                    // Emptied: back to the trending list, and the same words may be searched again.
                    pause[0].typed("");
                    if (current[0] != null && !current[0].isEmpty()) {
                        pause[0].failed(current[0]);
                        ask.accept("");
                    }
                } else pause[0].typed(words);
            }
            @Override public void afterTextChanged(Editable text) {}
        });
        field.setOnEditorActionListener((view, action, event) -> {
            if (GifPicker.trending(field.getText().toString())) return true;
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
        // What the person sees before typing: the trending GIFs, if they can be read.
        main.post(() -> { if (!closed) ask.accept(""); });
        return window;
    }

    private static void showStatus(TextView status, String text) {
        status.setText(text);
        status.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    /** Drops the previews and whatever is still on its way. */
    void close() {
        if (closed) return;
        closed = true;
        Log.i(GifPicker.LOG_TAG, GifPicker.closeLine(seen.size(), broken.size(), saver.sparing()));
        reads.shutdownNow();
        pictures.shutdownNow();
        files.evictAll();
        shown.evictAll();
    }
}
