package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.database.ContentObserver;
import android.graphics.Bitmap;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.CancellationSignal;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
import android.provider.Settings;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.GridView;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * The part of the attach sheet above its rows: the recent photos and videos of the phone, or the one row that
 * asks to show them. Send and Edit hand the chosen addresses to whoever made it.
 *
 * <p>Everything it holds goes in {@link #close}.
 */
final class RecentMedia {
    static final int REQUEST = 75;

    interface Chosen {
        /**
         * @param small the pictures as the grid shows them, null for one that is not there
         * @param look whether they are looked at first, rather than sent at once
         */
        void go(List<Uri> files, List<Bitmap> small, boolean look);
    }

    private static final String PREFERENCES = "gallery", REFUSED = "refused";
    private static final long CACHE = 12L << 20;

    private final Activity activity;
    private final Palette palette;
    private final float density;
    private final Chosen chosen;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final LinearLayout view;

    private GalleryAccess.State state;
    private GalleryModel model;
    private GallerySource source;
    private GalleryModel.Cache<Bitmap> thumbnails;
    private ThreadPoolExecutor queries, loads;
    private ContentObserver observer;
    private GridView grid;
    private Adapter adapter;
    private Button button, look;
    private LinearLayout foot;
    private int side, cellSide, columns;
    private boolean closed;
    private final List<GalleryCell> cells = new ArrayList<>();

    /** Puts the section into {@code sheet} below its heading. Nothing is read or asked unless allowed already. */
    static RecentMedia add(Activity activity, Palette palette, LinearLayout sheet, Chosen chosen) {
        RecentMedia made = new RecentMedia(activity, palette, chosen);
        sheet.addView(made.view, Math.min(1, sheet.getChildCount()), new LinearLayout.LayoutParams(-1, -2));
        made.render();
        return made;
    }

    private RecentMedia(Activity activity, Palette palette, Chosen chosen) {
        this.activity = activity;
        this.palette = palette;
        this.chosen = chosen;
        density = activity.getResources().getDisplayMetrics().density;
        view = new LinearLayout(activity) {
            // Android's question and its settings both take the window's focus and give it back.
            @Override public void onWindowFocusChanged(boolean focused) {
                super.onWindowFocusChanged(focused);
                if (focused && !closed && access() != state) render();
            }
        };
        view.setOrientation(LinearLayout.VERTICAL);
    }

    /** The sheet showing these pictures is kept out of screenshots while app lock is on. */
    void shownIn(Dialog sheet) {
        LockGate.guard(sheet.getWindow());
        sheet.setOnDismissListener(d -> close());
    }

    private GalleryAccess.State access() {
        return GalleryAccess.of(Build.VERSION.SDK_INT,
                name -> activity.checkSelfPermission(name) == PackageManager.PERMISSION_GRANTED);
    }

    private SharedPreferences preferences() {
        return activity.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
    }

    private void render() {
        if (closed) return;
        state = access();
        view.removeAllViews();
        if (state == GalleryAccess.State.NONE) {
            stop();
            view.addView(row(GalleryAccess.SHOW, preferences().getBoolean(REFUSED, false)
                    ? GalleryAccess.REFUSED_NOTE : GalleryAccess.SHOW_NOTE, v -> ask()));
            return;
        }
        if (state == GalleryAccess.State.SELECTED)
            view.addView(row(GalleryAccess.SELECT_MORE, GalleryAccess.SELECTED_NOTE, v -> request()));
        boolean first = model == null;
        if (first) start();
        // Send lies over the grid, so that the first choice moves nothing under the finger.
        FrameLayout area = new FrameLayout(activity);
        if (grid.getParent() != null) ((ViewGroup) grid.getParent()).removeAllViews();
        area.addView(grid, new FrameLayout.LayoutParams(-1, -1));
        FrameLayout.LayoutParams low = new FrameLayout.LayoutParams(-1, px(48), Gravity.BOTTOM);
        low.setMargins(px(16), 0, px(16), px(8));
        if (foot.getParent() != null) ((ViewGroup) foot.getParent()).removeView(foot);
        area.addView(foot, low);
        view.addView(area, new LinearLayout.LayoutParams(-1, height()));
        if (first) model.start();
        else model.reload();
        refresh();
    }

    /** As high as its rows, up to two fifths of the screen. */
    private int height() {
        int lines = (model.size() + columns - 1) / columns, line = cellSide + px(2);
        return Math.min(lines * line, Math.round(activity.getResources().getDisplayMetrics().heightPixels * .4f));
    }

    private void ask() {
        boolean explain = false;
        for (String name : GalleryAccess.wanted(Build.VERSION.SDK_INT))
            explain |= activity.shouldShowRequestPermissionRationale(name);
        if (!GalleryAccess.settingsOnly(preferences().getBoolean(REFUSED, false), explain)) {
            request();
            return;
        }
        try {
            activity.startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.fromParts("package", activity.getPackageName(), null)));
        } catch (RuntimeException unavailable) { note("Android's settings could not be opened"); }
    }

    private void request() {
        try { activity.requestPermissions(GalleryAccess.wanted(Build.VERSION.SDK_INT), REQUEST); }
        catch (RuntimeException unavailable) { note("Android could not ask"); }
    }

    /** The answer to {@link #request}. An interrupted question, with no results, is not a refusal. */
    void answered(int[] results) {
        if (closed) return;
        if (access() != GalleryAccess.State.NONE) preferences().edit().remove(REFUSED).apply();
        else if (results != null && results.length > 0) preferences().edit().putBoolean(REFUSED, true).apply();
        render();
    }

    private void start() {
        int width = activity.getResources().getDisplayMetrics().widthPixels;
        columns = GalleryModel.columns(Math.round(width / density));
        cellSide = (width - (columns - 1) * px(2)) / columns;
        side = Math.min(384, cellSide);
        source = new GallerySource(activity);
        thumbnails = new GalleryModel.Cache<>(CACHE, Bitmap::getAllocationByteCount);
        queries = pool(1);
        loads = pool(2);
        GallerySource from = source;
        ThreadPoolExecutor worker = queries;
        model = new GalleryModel(from, new GalleryModel.Runner() {
            @Override public <T> void run(Supplier<T> work, Consumer<T> done) {
                worker.execute(() -> {
                    T found = null;
                    try { found = work.get(); }
                    catch (RuntimeException | OutOfMemoryError failed) { /* Told as nothing found. */ }
                    T result = found;
                    main.post(() -> done.accept(result));
                });
            }
        }, new GalleryModel.Listener() {
            @Override public void changed() {
                adapter.notifyDataSetChanged();
                // No blank block for a gallery with little or nothing in it.
                View area = (View) grid.getParent();
                int high = height();
                if (area != null && area.getLayoutParams().height != high) {
                    area.getLayoutParams().height = high;
                    area.requestLayout();
                }
                refresh();
            }
            @Override public void picked() { refresh(); }
            @Override public void gone(int number) { note(GalleryModel.goneWords(number)); }
        }, AttachChoices.MOST);

        grid = new GridView(activity) {
            // The sheet scrolls as a whole; a drag that starts on the grid is the grid's.
            @Override public boolean dispatchTouchEvent(MotionEvent event) {
                if (event.getActionMasked() == MotionEvent.ACTION_DOWN)
                    getParent().requestDisallowInterceptTouchEvent(true);
                return super.dispatchTouchEvent(event);
            }
        };
        grid.setNumColumns(columns);
        grid.setVerticalSpacing(px(2));
        grid.setHorizontalSpacing(px(2));
        grid.setClipToPadding(false);
        adapter = new Adapter();
        grid.setAdapter(adapter);
        grid.setRecyclerListener(cell -> drop((GalleryCell) cell));

        button = button(palette.outgoing, palette.inkOn(palette.outgoing), false);
        look = button(palette.background, palette.ink, true);
        look.setText("Edit");
        foot = new LinearLayout(activity);
        foot.addView(look, new LinearLayout.LayoutParams(0, -1, 1));
        LinearLayout.LayoutParams wide = new LinearLayout.LayoutParams(0, -1, 2);
        wide.setMarginStart(px(8));
        foot.addView(button, wide);

        observer = new ContentObserver(main) {
            private final Runnable again = () -> { if (model != null) model.reload(); };
            @Override public void onChange(boolean self) {
                // A burst of changes is read once.
                main.removeCallbacks(again);
                main.postDelayed(again, 300);
            }
        };
        activity.getContentResolver().registerContentObserver(Uri.parse("content://" + MediaStore.AUTHORITY + "/external"),
                true, observer);
    }

    private Button button(int color, int ink, boolean first) {
        Button made = new Button(activity);
        made.setAllCaps(false);
        made.setTextColor(ink);
        made.setTextSize(16);
        made.setStateListAnimator(null);
        GradientDrawable fill = new GradientDrawable();
        fill.setCornerRadius(px(24));
        fill.setColor(color);
        if (first) fill.setStroke(px(1), palette.divider);
        made.setBackground(fill);
        made.setOnClickListener(v -> handOn(first));
        return made;
    }

    private static ThreadPoolExecutor pool(int threads) {
        ThreadPoolExecutor made = new ThreadPoolExecutor(threads, threads, 5, TimeUnit.SECONDS,
                new LinkedBlockingQueue<>());
        made.allowCoreThreadTimeOut(true);
        return made;
    }

    private void tapped(GalleryModel.Item item) {
        if (model == null || item == null) return;
        if (!model.toggle(item)) note(GalleryModel.tooMany(model.most()));
    }

    private void handOn(boolean looked) {
        if (model == null || model.count() == 0) return;
        List<Uri> files = new ArrayList<>(model.count());
        List<Bitmap> small = new ArrayList<>(model.count());
        for (GalleryModel.Item item : model.selected()) {
            files.add(GallerySource.uri(item));
            small.add(thumbnails.get(item.key));
        }
        chosen.go(files, small, looked);
    }

    private void refresh() {
        if (model == null) return;
        int count = model.count();
        foot.setVisibility(count > 0 ? View.VISIBLE : View.GONE);
        // The last row can be scrolled clear of the button.
        int below = count > 0 ? px(64) : 0;
        if (grid.getPaddingBottom() != below) grid.setPadding(0, 0, 0, below);
        if (count > 0) button.setText(GalleryModel.send(count));
        for (int i = 0; i < grid.getChildCount(); i++) {
            GalleryCell cell = (GalleryCell) grid.getChildAt(i);
            if (cell.item != null) cell.show(cell.item, model.order(cell.item.id));
        }
    }

    private final class Adapter extends BaseAdapter {
        @Override public int getCount() { return model == null ? 0 : model.size(); }
        @Override public Object getItem(int position) { return model.at(position); }
        @Override public long getItemId(int position) { return model.at(position).id; }
        @Override public boolean hasStableIds() { return true; }

        @Override public View getView(int position, View reused, ViewGroup parent) {
            GalleryCell cell;
            if (reused instanceof GalleryCell) cell = (GalleryCell) reused;
            else {
                GalleryCell made = new GalleryCell(activity, palette);
                // On the cell and not the grid: a grid gives no item clicks for a cell that takes focus.
                made.setOnClickListener(v -> tapped(made.item));
                cell = made;
                cells.add(cell);
            }
            GalleryModel.Item item = model.at(position);
            if (cell.item != item) {
                drop(cell);
                cell.picture(null);
            }
            cell.show(item, model.order(item.id));
            if (!cell.pictured()) picture(cell, item);
            model.showing(position);
            return cell;
        }
    }

    private void picture(GalleryCell cell, GalleryModel.Item item) {
        Bitmap kept = thumbnails.get(item.key);
        if (kept != null) {
            cell.picture(kept);
            return;
        }
        if (cell.loading != null) return;
        CancellationSignal cancel = new CancellationSignal();
        GallerySource from = source;
        int wanted = side;
        Runnable load = () -> {
            if (cancel.isCanceled()) return;
            Bitmap made = from.thumbnail(item, wanted, cancel);
            main.post(() -> {
                if (closed || cancel.isCanceled() || cell.item != item) return;
                cell.cancel = null;
                // One that cannot be made stays an empty square and is not tried again while it is shown.
                if (made == null) return;
                cell.loading = null;
                thumbnails.put(item.key, made);
                cell.picture(made);
                cell.invalidate();
            });
        };
        cell.loading = load;
        cell.cancel = cancel;
        loads.execute(load);
    }

    /** Work for a cell that scrolled away is given up. */
    private void drop(GalleryCell cell) {
        if (cell.cancel != null) cell.cancel.cancel();
        if (cell.loading != null && loads != null) loads.remove(cell.loading);
        cell.cancel = null;
        cell.loading = null;
    }

    private void stop() {
        if (model == null) return;
        activity.getContentResolver().unregisterContentObserver(observer);
        main.removeCallbacksAndMessages(null);
        for (GalleryCell cell : cells) {
            drop(cell);
            cell.picture(null);
        }
        cells.clear();
        model.close();
        queries.shutdownNow();
        loads.shutdownNow();
        thumbnails.clear();
        grid.setAdapter(null);
        model = null;
        source = null;
        observer = null;
        grid = null;
        adapter = null;
        button = look = null;
        foot = null;
    }

    void close() {
        if (closed) return;
        stop();
        closed = true;
    }

    private void note(String words) {
        if (!closed) Toast.makeText(activity, words, Toast.LENGTH_SHORT).show();
    }

    private View row(String label, String note, View.OnClickListener tapped) {
        LinearLayout row = new LinearLayout(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        row.setOrientation(LinearLayout.VERTICAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(px(72));
        // In line with the words of the rows below, which have a picture before them.
        row.setPaddingRelative(px(72), px(8), px(16), px(8));
        row.setFocusable(true);
        row.setContentDescription(label + ". " + note);
        row.setOnClickListener(tapped);
        row.addView(words(label, 16, palette.ink));
        row.addView(words(note, 14, palette.muted));
        return row;
    }

    private TextView words(String value, int size, int color) {
        TextView text = new TextView(activity);
        text.setText(value);
        text.setTextSize(size);
        text.setTextColor(color);
        text.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return text;
    }

    private int px(int dp) { return Math.round(dp * density); }
}
