package org.messengpui.nativeapp;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.graphics.drawable.StateListDrawable;
import android.os.Handler;
import android.os.Looper;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.GridView;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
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
 * kept in memory only. Choosing a sticker hands it to the host, which sends it.
 */
final class StickerShelf {
    interface Host {
        /** The running session for this account, or 0. */
        long handle();
        /** A sticker whose picture is on show was tapped. */
        void chosen(long sticker, Drawable still);
    }

    private static final int EDGE_DP = 76;
    private static final int CACHE_BYTES = 4 * 1024 * 1024;

    private final Activity activity;
    private final Palette palette;
    private final Host host;
    private final DataSaver saver;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService reads = Executors.newSingleThreadExecutor();
    private final ThreadPoolExecutor pictures = new ThreadPoolExecutor(4, 4, 5, TimeUnit.SECONDS,
            new ArrayBlockingQueue<>(48), new ThreadPoolExecutor.AbortPolicy());
    private final LruCache<Long, Bitmap> cache = new LruCache<Long, Bitmap>(CACHE_BYTES) {
        @Override protected int sizeOf(Long key, Bitmap value) { return value.getAllocationByteCount(); }
    };
    /** Tapped while pictures were held back, being fetched, and fetched in vain. */
    private final Set<Long> tapped = new HashSet<>(), loading = new HashSet<>(), broken = new HashSet<>();
    private boolean closed;
    private final StickerMotion motion;
    private final StickerFiles files;
    /** Which sticker each cell shows. */
    private final java.util.Map<ImageView, StickerList.Item> bound = new java.util.WeakHashMap<>();
    /** Every cover of a tray is wanted, so none is turned away as a sticker out of sight is. */
    private final ExecutorService covers = Executors.newFixedThreadPool(2);

    StickerShelf(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.host = host;
        saver = new DataSaver(activity);
        motion = new StickerMotion(activity);
        files = new StickerFiles(activity.getCacheDir());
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
            view.setVerticalScrollBarEnabled(false);
            view.setSelector(android.R.color.transparent);
            view.setAdapter(adapter);
            motion.follow(view);
            view.setOnItemClickListener((parent, cell, index, id) -> {
                if (index >= 0 && index < list.items.size()) tap((ImageView) cell, list.items.get(index));
            });
        }
    }

    /** Shows a sticker, and its picture as soon as that is there. One that moves then starts to. */
    private void bind(ImageView cell, StickerList.Item item) {
        long sticker = item.id;
        String key = Long.toString(sticker);
        bound.put(cell, item);
        motion.keep(cell, key);
        String name = item.name.isEmpty() ? "Sticker" : "Sticker: " + item.name;
        Bitmap held = cache.get(sticker);
        if (held != null || motion.moving(cell, key)) {
            if (!motion.moving(cell, key)) cell.setImageBitmap(held);
            cell.setContentDescription(name);
            long session = host.handle();
            if (session != 0) motion.offer(cell, key, () -> file(files, session, sticker, true));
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
        cell.setImageDrawable(null);
        cell.setContentDescription(name + ". Loading");
        fetch(sticker);
    }

    /** Worker only. The file of a listed sticker, or null; for a moving one also when it stands still. */
    static byte[] file(StickerFiles files, long session, long sticker, boolean moving) {
        return files.get(sticker, moving, () -> moving ? NativeCatalog.movingStickerNative(session, sticker)
                : NativeCatalog.stickerPictureNative(session, sticker));
    }

    private void fetch(long sticker) {
        long session = host.handle();
        if (closed || session == 0 || !loading.add(sticker)) return;
        int edge = StickerTray.gridEdge(dp(EDGE_DP));
        try {
            pictures.execute(() -> {
                Bitmap decoded = null;
                try {
                    byte[] data = file(files, session, sticker, false);
                    if (data != null) decoded = WebChatTools.sample(data, edge);
                } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { decoded = null; }
                Bitmap made = decoded;
                main.post(() -> {
                    loading.remove(sticker);
                    if (closed) return;
                    if (made != null) cache.put(sticker, made);
                    else broken.add(sticker);
                    for (java.util.Map.Entry<ImageView, StickerList.Item> one : new java.util.ArrayList<>(bound.entrySet()))
                        if (one.getKey() != null && one.getValue().id == sticker) bind(one.getKey(), one.getValue());
                });
            });
        } catch (RejectedExecutionException full) {
            // Bound again, and asked for again, when it next comes into view.
            loading.remove(sticker);
        }
    }

    /**
     * The keys under the sticker page: the two given, then the cover of each pack of the account's tray, which
     * shows that pack in {@code page}. More packs are read as the strip is moved to its end.
     */
    View strip(LinearLayout page, Runnable recent, Runnable favorites, Runnable leaving) {
        HorizontalScrollView strip = new HorizontalScrollView(activity);
        strip.setHorizontalScrollBarEnabled(false);
        strip.setFillViewport(true);
        LinearLayout keys = new LinearLayout(activity);
        keys.setGravity(Gravity.CENTER_VERTICAL);
        keys.setPadding(dp(4), 0, dp(4), 0);
        strip.addView(keys);
        float density = activity.getResources().getDisplayMetrics().density;
        PanelKey lately = EmojiGrid.key(activity, PanelKey.Icon.CLOCK, "Recently used stickers", palette, density);
        PanelKey starred = EmojiGrid.key(activity, PanelKey.Icon.STAR, "Favorite stickers", palette, density);
        add(keys, lately, recent);
        add(keys, starred, favorites);
        mark(keys, lately);
        StickerList packs = new StickerList();
        int own = keys.getChildCount();
        Runnable[] load = new Runnable[1];
        TextView again = button("Try again", () -> load[0].run());
        load[0] = () -> {
            boolean next = !packs.items.isEmpty();
            int ticket = packs.ask(next);
            if (ticket == 0) return;
            keys.removeView(again);
            read(session -> NativeCatalog.stickerTrayNative(session, next), lines -> {
                if (!packs.answer(ticket, lines, true)) return;
                for (int i = keys.getChildCount() - own; i < packs.items.size(); i++) {
                    StickerList.Item pack = packs.items.get(i);
                    add(keys, cover(pack), () -> {
                        leaving.run();
                        page.removeAllViews();
                        showPack(page, pack);
                    });
                }
                if (packs.failed()) keys.addView(again, new LinearLayout.LayoutParams(-2, dp(48)));
            });
        };
        strip.setOnScrollChangeListener((view, x, y, oldX, oldY) -> {
            if (packs.more() && x + strip.getWidth() > keys.getWidth() - dp(96)) load[0].run();
        });
        load[0].run();
        return strip;
    }

    private void add(LinearLayout keys, View key, Runnable open) {
        PressMark.round(key, palette);
        key.setOnClickListener(view -> {
            if (closed || view.isSelected()) return;
            mark(keys, view);
            open.run();
        });
        keys.addView(key, new LinearLayout.LayoutParams(dp(48), dp(48)));
    }

    private static void mark(LinearLayout keys, View chosen) {
        for (int i = 0; i < keys.getChildCount(); i++) {
            View key = keys.getChildAt(i);
            if (key instanceof PanelKey) ((PanelKey) key).select(key == chosen);
            else key.setSelected(key == chosen);
        }
    }

    /** A pack's key: its cover, and until that is there the outline of a sticker. */
    private View cover(StickerList.Item pack) {
        ImageView key = new ImageView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        key.setContentDescription(pack.name.isEmpty() ? "Sticker pack" : pack.name);
        key.setFocusable(true);
        key.setPadding(dp(10), dp(10), dp(10), dp(10));
        key.setScaleType(ImageView.ScaleType.FIT_CENTER);
        GradientDrawable chip = new GradientDrawable();
        chip.setColor(palette.surface);
        chip.setCornerRadius(dp(12));
        StateListDrawable ground = new StateListDrawable();
        ground.addState(new int[]{android.R.attr.state_selected}, new InsetDrawable(chip, dp(4)));
        key.setBackground(ground);
        // An inset is also a padding, which would leave the picture no room.
        key.setPadding(dp(10), dp(10), dp(10), dp(10));
        key.setImageDrawable(ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.STICKER, palette.muted));
        long session = host.handle();
        try {
            covers.execute(() -> {
                Bitmap decoded = null;
                try {
                    byte[] data = NativeCatalog.packCoverNative(session, pack.id);
                    if (data != null) decoded = WebChatTools.sample(data, dp(28));
                } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { decoded = null; }
                Bitmap made = decoded;
                main.post(() -> { if (!closed && made != null) key.setImageBitmap(made); });
            });
        } catch (RejectedExecutionException shut) { /* The outline stays. */ }
        return key;
    }

    /** One pack. Its further stickers are read as the end comes near. */
    private void showPack(LinearLayout page, StickerList.Item pack) {
        TextView status = line();
        page.addView(status);
        Button again = button("Try again", () -> {});
        page.addView(again, new LinearLayout.LayoutParams(-1, dp(48)));
        Grid grid = new Grid();
        page.addView(grid.view, new LinearLayout.LayoutParams(-1, 0, 1));
        Runnable show = () -> {
            StickerList list = grid.list;
            status.setText(list.failed() ? "Couldn\u2019t load stickers"
                    : !list.busy() && list.items.isEmpty() ? "No stickers to show" : "");
            status.setVisibility(status.getText().length() == 0 ? View.GONE : View.VISIBLE);
            again.setVisibility(list.failed() ? View.VISIBLE : View.GONE);
            grid.adapter.notifyDataSetChanged();
        };
        Runnable load = () -> {
            boolean next = !grid.list.items.isEmpty();
            int ticket = grid.list.ask(next);
            if (ticket == 0) return;
            read(session -> NativeCatalog.stickerPackNative(session, pack.id, next), lines -> {
                if (grid.list.answer(ticket, lines, true)) show.run();
            });
        };
        again.setOnClickListener(view -> load.run());
        grid.view.setOnScrollListener(new AbsListView.OnScrollListener() {
            @Override public void onScrollStateChanged(AbsListView view, int state) {}
            @Override public void onScroll(AbsListView view, int first, int visible, int total) {
                motion.place();
                if (total > 0 && first + visible > total - 10 && grid.list.more() && !grid.list.failed()) load.run();
            }
        });
        load.run();
        show.run();
    }

    private void tap(ImageView cell, StickerList.Item item) {
        if (closed) return;
        long sticker = item.id;
        // What is on show decides, not the kept pictures: a long pack pushes those out of memory.
        Drawable on = cell.getDrawable();
        if (on != null && !(on instanceof LoadMark) && !broken.contains(sticker)) {
            Bitmap still = cache.get(sticker);
            host.chosen(sticker, still == null ? null : new android.graphics.drawable.BitmapDrawable(activity.getResources(), still));
        }
        else {
            // Held back, or failed: a tap fetches it. Sending takes a second tap, on the picture.
            tapped.add(sticker);
            broken.remove(sticker);
            bind(cell, item);
        }
    }

    /** A row of the search: the stickers for its words, and for none those of the tray's first pack. */
    MediaSearch.Row row(Runnable changed) {
        HorizontalScrollView scroll = new HorizontalScrollView(activity);
        scroll.setHorizontalScrollBarEnabled(false);
        LinearLayout line = new LinearLayout(activity);
        line.setPadding(dp(12), 0, dp(12), 0);
        scroll.addView(line);
        StickerList list = new StickerList();
        LazyCells[] cells = new LazyCells[1];
        cells[0] = new LazyCells(scroll, false, this::bind);
        cells[0].moved = motion::place;
        return new MediaSearch.Row() {
            @Override public View view() { return scroll; }
            @Override public boolean busy() { return list.busy(); }
            @Override public boolean failed() { return list.failed(); }
            @Override public boolean empty() { return list.items.isEmpty(); }
            @Override public void ask(String words) {
                list.reset();
                for (int i = 0; i < line.getChildCount(); i++) motion.drop((ImageView) line.getChildAt(i));
                cells[0].clear();
                line.removeAllViews();
                scroll.scrollTo(0, 0);
                int ticket = list.ask(false);
                changed.run();
                read(session -> words.isEmpty() ? firstPack(session) : NativeCatalog.searchStickersNative(session, words), lines -> {
                    if (!list.answer(ticket, lines, false)) return;
                    for (StickerList.Item item : list.items) {
                        ImageView cell = new ImageView(activity) {
                            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
                        };
                        cell.setScaleType(ImageView.ScaleType.FIT_CENTER);
                        cell.setPadding(dp(4), dp(4), dp(4), dp(4));
                        cell.setOnClickListener(view -> tap(cell, item));
                        cells[0].add(cell, item);
                        line.addView(cell, new LinearLayout.LayoutParams(dp(EDGE_DP + 8), dp(EDGE_DP + 8)));
                    }
                    changed.run();
                    cells[0].later();
                });
            }
        };
    }

    /** Worker only. The stickers the tray's first pack starts with. */
    private static String[] firstPack(long session) {
        String[] packs = NativeCatalog.stickerTrayNative(session, false);
        if (packs == null || packs.length < 2) return null;
        String[] page = NativeCatalog.stickerPackNative(session, Long.parseLong(packs[1].substring(0, packs[1].indexOf('\t'))), false);
        return page == null || page.length == 0 ? null : java.util.Arrays.copyOfRange(page, 1, page.length);
    }

    /** Drops the pictures and whatever is still on its way. */
    void close() {
        closed = true;
        reads.shutdownNow();
        pictures.shutdownNow();
        covers.shutdownNow();
        motion.close();
        bound.clear();
        cache.evictAll();
    }
}
