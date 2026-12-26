package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.util.Log;
import android.text.format.DateUtils;
import android.text.format.Formatter;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.GridView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;

/**
 * One chat's media, files and links, newest first. It lists what is saved on this device and then, for a chat
 * without end-to-end encryption, what {@link ServerMedia} brings. A full file is fetched
 * only when it is opened. Reads run on one worker. Names and addresses are never logged.
 */
final class SharedMediaScreen {
    /** What the screen borrows from the chat. {@code parts} and {@code size} run on the worker. */
    interface Host {
        /** The running session, or 0. */
        long handle();
        long stamp(NativeInbox.Message row);
        <V extends ImageView & ChatMedia.Tile> boolean tile(V view, NativeInbox.Message row, long stamp);
        void drop(ImageView view);
        NativeWebSession.Part[] parts(long session, NativeInbox.Message row);
        long size(long session, NativeInbox.Message row);
        /** {@code around} is null, or the listed rows the viewer should step through. */
        void open(NativeInbox.Message row, List<NativeInbox.Message> around);
        void showInChat(NativeInbox.Message row);
    }

    private static final String[] TITLES = {"Media", "Files", "Links"};
    private static final String[] EMPTY = {"No photos or videos saved on this device",
            "No files saved on this device", "No links saved on this device"};
    private static final String[] NONE = {"No photos or videos", "No files", "No links"};
    private static final long REBIND_MS = 250, CHECK_MS = 200, RETRY_MS = 1_000;

    private final Activity activity;
    private final String account, path, thread;
    private final Palette palette;
    private final Host host;
    private final Runnable closed;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final SharedMedia.Tab[] tabs = {new SharedMedia.Tab(), new SharedMedia.Tab(), new SharedMedia.Tab()};
    private final TextView[] headings = new TextView[3];
    private final Map<ImageView, Boolean> tiles = new WeakHashMap<>();
    private final Runnable changed = () -> main.post(this::later);
    private final Runnable check = this::verify, rebind = this::refresh;
    private final Runnable ask = this::askServer, poll = this::pollServer;
    private final ServerMedia server;
    /** The open list: its saved entries with the server's among them. */
    private List<SharedMedia.Entry> shown = new ArrayList<>();
    private TextView footer;
    private NativeInbox.Changes changes;
    private Dialog dialog;
    private GridView grid;
    private TextView status;
    private BaseAdapter adapter;
    private int tab;
    /** Closed. Read by the viewer's worker too. */
    volatile boolean done;

    SharedMediaScreen(Activity activity, String account, String thread, Palette palette, Host host, Runnable closed) {
        this.activity = activity;
        this.account = account;
        this.thread = thread;
        this.palette = palette;
        this.host = host;
        this.closed = closed;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
        this.server = new ServerMedia(thread, new ServerMedia.Port() {
            public long handle() { return host.handle(); }
            public long open(long handle, String chat) { return NativeSharedMedia.openNative(handle, chat); }
            public boolean more(long handle, long visit, int list) {
                return NativeSharedMedia.moreNative(handle, visit, list);
            }
            public String[] result(long handle, long visit, int list) {
                return NativeSharedMedia.resultNative(handle, visit, list);
            }
            public void close(long handle, long visit) { NativeSharedMedia.closeNative(handle, visit); }
        });
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView text(CharSequence value, int size, int color) {
        TextView view = new TextView(activity);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return ScreenParts.fromStart(view);
    }

    private TextView button(CharSequence value, int size, int color) {
        TextView view = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        view.setGravity(Gravity.CENTER);
        view.setFocusable(true);
        return view;
    }

    void show() {
        dialog = new Dialog(activity, palette.dark ? android.R.style.Theme_Material_NoActionBar
                : android.R.style.Theme_Material_Light_NoActionBar);
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setBackgroundColor(palette.background);

        LinearLayout header = new LinearLayout(activity);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView back = button("✕", 20, palette.link);
        back.setContentDescription("Close media, files and links");
        back.setOnClickListener(v -> dismiss());
        header.addView(back, new LinearLayout.LayoutParams(dp(56), dp(64)));
        TextView heading = text("Media, files and links", 22, palette.ink);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        header.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        column.addView(header);

        LinearLayout strip = new LinearLayout(activity);
        for (int i = 0; i < TITLES.length; i++) {
            final int which = i;
            headings[i] = button(TITLES[i], 16, palette.muted);
            headings[i].setOnClickListener(v -> select(which));
            strip.addView(headings[i], new LinearLayout.LayoutParams(0, dp(48), 1));
        }
        column.addView(strip);

        status = text("", 14, palette.muted);
        ScreenParts.inCenter(status);
        status.setPadding(dp(16), dp(24), dp(16), dp(24));
        status.setOnClickListener(v -> {
            if (!tabs[tab].failed) return;
            tabs[tab].failed = false;
            render();
            more();
        });
        column.addView(status, new LinearLayout.LayoutParams(-1, -2));

        grid = new GridView(activity);
        grid.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
        grid.setOnScrollListener(new AbsListView.OnScrollListener() {
            @Override public void onScrollStateChanged(AbsListView view, int state) {
                if (state != SCROLL_STATE_TOUCH_SCROLL) return;
                server.scrolled(tab);
                main.post(ask);
            }
            @Override public void onScroll(AbsListView view, int first, int visible, int total) {
                if (visible <= 0) return;
                if (tabs[tab].wantsPage(first + visible - 1)) load(tab);
                // Not from inside the list's own layout.
                else main.post(ask);
            }
        });
        grid.setRecyclerListener(view -> { if (view instanceof Cell) host.drop((Cell) view); });
        grid.setOnItemClickListener((parent, view, position, id) -> open(position));
        grid.setOnItemLongClickListener((parent, view, position, id) -> offer(position));
        column.addView(grid, new LinearLayout.LayoutParams(-1, 0, 1));

        footer = button("", 15, palette.link);
        footer.setMinimumHeight(dp(48));
        footer.setPadding(dp(16), dp(8), dp(16), dp(8));
        footer.setVisibility(View.GONE);
        footer.setOnClickListener(v -> {
            if (done || server.loading(tab)) return;
            server.tapped(tab);
            if (server.want(tab, tabs[tab].complete(), true)) {
                render();
                pollServer();
            }
        });
        column.addView(footer, new LinearLayout.LayoutParams(-1, -2));

        dialog.setContentView(column);
        dialog.setOnDismissListener(d -> finished());
        Window window = dialog.getWindow();
        if (window != null) FullScreen.apply(window, palette);
        FullScreen.slides(window);
        dialog.show();
        if (window != null) window.setLayout(-1, -1);
        changes = NativeInbox.Changes.observe(path, account, changed);
        select(SharedMedia.MEDIA);
    }

    void dismiss() { if (dialog != null) dialog.dismiss(); }

    private void finished() {
        if (done) return;
        done = true;
        if (changes != null) changes.remove(changed);
        main.removeCallbacks(check);
        main.removeCallbacks(rebind);
        main.removeCallbacks(ask);
        main.removeCallbacks(poll);
        server.close();
        worker.shutdownNow();
        for (ImageView tile : new ArrayList<>(tiles.keySet())) host.drop(tile);
        tiles.clear();
        closed.run();
    }

    private void select(int which) {
        tab = which;
        tabs[which].failed = false;
        for (int i = 0; i < headings.length; i++) {
            headings[i].setTextColor(i == which ? palette.linkStrong : palette.muted);
            headings[i].setTypeface(Typeface.create("sans-serif", i == which ? Typeface.BOLD : Typeface.NORMAL));
            headings[i].setSelected(i == which);
        }
        boolean media = which == SharedMedia.MEDIA;
        int width = activity.getResources().getDisplayMetrics().widthPixels;
        grid.setAdapter(null);
        grid.setNumColumns(media ? Math.max(3, width / dp(128)) : 1);
        grid.setHorizontalSpacing(media ? dp(2) : 0);
        grid.setVerticalSpacing(media ? dp(2) : 0);
        server.opened(which);
        shown = ServerMedia.merge(tabs[which].entries, server.entries(which));
        adapter = media ? new Tiles() : new Lines();
        grid.setAdapter(adapter);
        render();
        more();
    }

    private void render() {
        SharedMedia.Tab state = tabs[tab];
        shown = ServerMedia.merge(state.entries, server.entries(tab));
        String message = !shown.isEmpty() ? null
                : state.failed ? "Couldn’t read the saved messages. Tap to try again."
                : !state.complete() ? "Looking through saved messages…"
                : server.ended(tab) ? NONE[tab] : EMPTY[tab];
        status.setVisibility(message == null ? View.GONE : View.VISIBLE);
        status.setText(message == null ? "" : message);
        String below = !state.complete() ? null
                : server.loading(tab) ? "Loading…"
                : server.failed(tab) ? "Couldn’t load more. Tap to try again."
                : server.offersMore(tab) ? "Load more" : null;
        footer.setVisibility(below == null ? View.GONE : View.VISIBLE);
        footer.setText(below == null ? "" : below);
        adapter.notifyDataSetChanged();
    }

    /** Asks the server only where the open list is at its end; {@link ServerMedia} keeps the rest of the rule. */
    private void askServer() {
        if (done) return;
        SharedMedia.Tab state = tabs[tab];
        boolean nearEnd = grid.getLastVisiblePosition() >= shown.size() - SharedMedia.AHEAD - 1;
        if (server.want(tab, state.complete() && !state.loading, nearEnd)) {
            render();
            pollServer();
        }
    }

    private void pollServer() {
        main.removeCallbacks(poll);
        if (done) return;
        if (server.poll()) {
            String report = server.takeReport();
            // Procedure names and counts only, so that a live check can see what an answer held.
            if (report != null) Log.i("MessengerMedia", "shared media " + report);
            int before = shown.size();
            render();
            // A page of messages the list already shows leaves nothing new to look at.
            if (shown.size() == before && server.offersMore(tab)) {
                server.scrolled(tab);
                askServer();
            } else more();
        }
        for (int i = 0; i < tabs.length; i++) {
            if (server.loading(i)) {
                main.postDelayed(poll, ServerMedia.POLL_MS);
                break;
            }
        }
    }

    private void refresh() { if (!done) adapter.notifyDataSetChanged(); }

    private void more() {
        grid.post(() -> {
            if (done) return;
            if (tabs[tab].wantsPage(grid.getLastVisiblePosition())) load(tab);
            else askServer();
        });
    }

    private void load(int which) {
        SharedMedia.Tab state = tabs[which];
        state.loading = true;
        String cursor = state.cursor();
        long revision = changes.revision();
        try {
            worker.execute(() -> {
                NativeGallery.Page page = null;
                List<SharedMedia.Entry> read = null;
                try {
                    page = NativeGallery.pageNative(path, account, thread, which, cursor, SharedMedia.PAGE);
                    if (page != null) read = entries(which, page, new HashMap<>());
                } catch (RuntimeException | LinkageError | OutOfMemoryError failed) { page = null; read = null; }
                NativeGallery.Page found = page;
                List<SharedMedia.Entry> list = read;
                main.post(() -> {
                    if (done) return;
                    if (found == null || list == null) state.failed();
                    else {
                        if (found.encrypted) server.off();
                        state.loaded(list, found.next);
                    }
                    // A change during the read may have withdrawn one of the rows it returned.
                    if (changes.revision() != revision) later();
                    if (which == tab) {
                        render();
                        more();
                    }
                });
            });
        } catch (RejectedExecutionException closing) { state.loading = false; }
    }

    /** Worker only. A file already listed keeps its name and size. */
    private List<SharedMedia.Entry> entries(int which, NativeGallery.Page page, Map<String, SharedMedia.Entry> known) {
        List<SharedMedia.Entry> list = new ArrayList<>(page.rows.length);
        for (NativeInbox.Message row : page.rows) {
            if (which == SharedMedia.LINKS) {
                for (String url : ChatLinks.web(row.body)) list.add(new SharedMedia.Entry(row, url, null, 0));
            } else if (which == SharedMedia.MEDIA) {
                list.add(new SharedMedia.Entry(row, null, null, 0));
            } else {
                SharedMedia.Entry old = known.get(row.id);
                // A file whose link has come since has a name now.
                if (old != null && old.row.body.equals(row.body)
                        && (page.encrypted || !old.name.equals(NativeInbox.Message.placeholder(row.kind)))) {
                    list.add(new SharedMedia.Entry(row, null, old.name, old.size));
                    continue;
                }
                long session = host.handle();
                // Reading the parts waits for a link that is not here. The stamp only asks for it.
                NativeWebSession.Part[] parts = session == 0 || !page.encrypted && host.stamp(row) == 0 ? null
                        : host.parts(session, row);
                int count = parts == null ? 0 : parts.length;
                String name = SharedMedia.fileName(row.kind, row.body, page.encrypted,
                        count == 0 ? null : parts[0].filename, count);
                list.add(new SharedMedia.Entry(row, null, name,
                        session != 0 && page.encrypted ? host.size(session, row) : 0));
            }
        }
        return list;
    }

    private void later() {
        if (done) return;
        main.removeCallbacks(check);
        main.postDelayed(check, CHECK_MS);
    }

    /** Re-reads what is listed, so an unsent or removed message leaves the screen. */
    private void verify() {
        if (done) return;
        if (server.refresh()) {
            render();
            more();
        } else if (tab == SharedMedia.MEDIA) refresh(); // A link may have come for a tile that had none.
        for (int i = 0; i < tabs.length; i++) {
            final int which = i;
            List<String[]> groups = tabs[which].checks();
            if (groups.isEmpty()) continue;
            Map<String, SharedMedia.Entry> known = new HashMap<>();
            if (which == SharedMedia.FILES) for (SharedMedia.Entry e : tabs[which].entries) known.put(e.row.id, e);
            try {
                worker.execute(() -> {
                    for (String[] group : groups) {
                        List<SharedMedia.Entry> read = null;
                        try {
                            NativeGallery.Page page = NativeGallery.currentNative(path, account, thread, which, group);
                            if (page != null) read = entries(which, page, known);
                        } catch (RuntimeException | LinkageError | OutOfMemoryError failed) { read = null; }
                        List<SharedMedia.Entry> current = read;
                        main.post(() -> {
                            if (done) return;
                            if (current == null) {
                                main.removeCallbacks(check);
                                main.postDelayed(check, RETRY_MS);
                            } else if (tabs[which].keep(group, current) && which == tab) {
                                render();
                                more();
                            }
                        });
                    }
                });
            } catch (RejectedExecutionException closing) { return; }
        }
    }

    private SharedMedia.Entry entry(int position) {
        return position >= 0 && position < shown.size() ? shown.get(position) : null;
    }

    private void open(int position) {
        SharedMedia.Entry chosen = entry(position);
        if (chosen == null) return;
        if (chosen.url != null) {
            ChatLinks.open(activity, chosen.url);
            return;
        }
        // With entries that are not saved, the saved gallery alone would miss neighbours.
        List<NativeInbox.Message> around = null;
        if (tab == SharedMedia.MEDIA && !server.entries(tab).isEmpty()) {
            around = new ArrayList<>(shown.size());
            for (SharedMedia.Entry listed : shown) around.add(listed.row);
        }
        host.open(chosen.row, around);
    }

    private boolean offer(int position) {
        SharedMedia.Entry chosen = entry(position);
        // Only a saved message can be shown in the chat.
        if (chosen == null || chosen.row.unsaved) return false;
        new ChatQuestion(activity).setItems(new String[] {"Show in chat"}, (d, which) -> {
            if (done) return;
            dismiss();
            host.showInChat(chosen.row);
        }).show();
        return true;
    }

    private String date(long time) {
        // A server entry may not say when it was sent.
        return time <= 0 ? "" : DateUtils.formatDateTime(activity, time, DateUtils.FORMAT_SHOW_DATE | DateUtils.FORMAT_ABBREV_MONTH);
    }

    /** A square thumbnail. */
    private static final class Cell extends ImageView implements ChatMedia.Tile {
        Cell(Context context) {
            super(context);
            setScaleType(ScaleType.CENTER_CROP);
        }

        @Override protected void onMeasure(int width, int height) { super.onMeasure(width, width); }
    }

    private final class Tiles extends BaseAdapter {
        @Override public int getCount() { return shown.size(); }
        @Override public Object getItem(int position) { return shown.get(position); }
        @Override public long getItemId(int position) { return position; }

        @Override public View getView(int position, View old, ViewGroup parent) {
            Cell cell = old instanceof Cell ? (Cell) old : new Cell(activity);
            cell.setBackgroundColor(palette.surface);
            tiles.put(cell, Boolean.TRUE);
            NativeInbox.Message row = shown.get(position).row;
            cell.setContentDescription((row.kind == NativeInbox.KIND_VIDEO ? "Video, " : "Photo, ")
                    + date(row.timestampMs));
            if (!host.tile(cell, row, host.stamp(row))) {
                main.removeCallbacks(rebind);
                main.postDelayed(rebind, REBIND_MS);
            }
            return cell;
        }
    }

    private final class Lines extends BaseAdapter {
        @Override public int getCount() { return shown.size(); }
        @Override public Object getItem(int position) { return shown.get(position); }
        @Override public long getItemId(int position) { return position; }

        @Override public View getView(int position, View old, ViewGroup parent) {
            LinearLayout line = old instanceof LinearLayout ? (LinearLayout) old : null;
            if (line == null) {
                line = new LinearLayout(activity);
                line.setOrientation(LinearLayout.VERTICAL);
                line.setPadding(dp(16), dp(8), dp(16), dp(8));
                line.setMinimumHeight(dp(64));
                TextView title = text("", 16, palette.ink);
                title.setMaxLines(2);
                title.setEllipsize(TextUtils.TruncateAt.END);
                line.addView(title);
                line.addView(text("", 14, palette.muted));
            }
            SharedMedia.Entry entry = shown.get(position);
            TextView title = (TextView) line.getChildAt(0);
            title.setText(entry.url != null ? entry.url : entry.name);
            title.setTextColor(entry.url != null ? palette.link : palette.ink);
            String when = date(entry.row.timestampMs);
            ((TextView) line.getChildAt(1)).setText(entry.size > 0
                    ? Formatter.formatShortFileSize(activity, entry.size) + " · " + when : when);
            return line;
        }
    }
}
