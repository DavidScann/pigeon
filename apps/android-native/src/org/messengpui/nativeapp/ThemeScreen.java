package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.drawable.Drawable;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.ForegroundColorSpan;
import android.util.DisplayMetrics;
import android.view.View;
import android.view.WindowInsets;
import android.widget.ArrayAdapter;
import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;
import java.util.function.LongSupplier;

/**
 * The themes of one inbox: what each chat wears, the list the pickers show, and the background behind the
 * open chat. The list is asked for when a picker is opened. A theme a chat wears that is not kept is read by itself.
 */
final class ThemeScreen {
    private final Activity activity;
    private final String account;
    private final Palette palette;
    private final LongSupplier session;
    /** Colours picked on this device, which go before any theme. */
    private final SharedPreferences colours;
    private final ChatThemes themes;
    private final DataSaver saver;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    /** Who waits for the list that is being read, or null. */
    private List<Runnable> waiting;
    private boolean disposed;
    /** When each theme the list did not hold was last asked for. */
    private final Map<Long, Long> asked = new java.util.HashMap<>();
    private static final long ASK_AGAIN_MS = 60_000;
    /** Told when a list read by itself may have changed what the open chat wears. */
    Runnable changed;

    private ThemeBackdrop backdrop;
    private ThemeLook shown;
    private String shownThread;

    ThemeScreen(Activity activity, String account, Palette palette, SharedPreferences colours, LongSupplier session) {
        this.activity = activity;
        this.account = account;
        this.palette = palette;
        this.colours = colours;
        this.session = session;
        saver = new DataSaver(activity);
        SharedPreferences kept = activity.getSharedPreferences(preferences(account), Context.MODE_PRIVATE);
        themes = new ChatThemes(new ChatThemes.Store() {
            @Override public long get(String key) { return kept.getLong(key, 0); }
            @Override public void put(String key, long id) {
                if (id > 0) kept.edit().putLong(key, id).apply();
                else kept.edit().remove(key).apply();
            }
        }, new ChatThemes.Source() {
            @Override public String[] cached() {
                try { return NativeCatalog.cachedThemesNative(inbox(activity, account), account); }
                catch (RuntimeException | LinkageError unavailable) { return null; }
            }
            @Override public String[] fetch() {
                long handle = session.getAsLong();
                if (handle == 0) return null;
                try { return NativeCatalog.themesNative(handle); }
                catch (RuntimeException | LinkageError unavailable) { return null; }
            }
            @Override public String[] cachedWorn() {
                try { return NativeCatalog.cachedWornThemesNative(inbox(activity, account), account); }
                catch (RuntimeException | LinkageError unavailable) { return null; }
            }
            @Override public String[] fetch(long id) {
                long handle = session.getAsLong();
                if (handle == 0) return null;
                try { return NativeCatalog.themeNative(handle, id); }
                catch (RuntimeException | LinkageError unavailable) { return null; }
            }
            @Override public long named(String thread) {
                long handle = session.getAsLong();
                if (handle == 0) return 0;
                try { return NativeCatalog.themeIdNative(handle, thread); }
                catch (RuntimeException | LinkageError unavailable) { return 0; }
            }
        });
    }

    private static String preferences(String account) { return "chat-themes-" + account; }

    private static String inbox(Context context, String account) {
        return new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    private static File art(Context context, String account) {
        return new File(context.getCacheDir(), "theme-art-" + account);
    }

    /** Drops everything kept of themes for this account, at sign-out. */
    static void forget(Context context, String account) {
        context.getSharedPreferences(preferences(account), Context.MODE_PRIVATE).edit().clear().commit();
        new File(context.getNoBackupFilesDir(), "theme-list-" + account + ".tsv").delete();
        new File(context.getNoBackupFilesDir(), "theme-worn-" + account + ".tsv").delete();
        ThemeArt.clear(art(context, account));
    }

    /** What the chat wears, or null. */
    ThemeLook look(String thread) {
        return themes.look(thread, palette.dark, thread != null && colours.contains(thread));
    }

    /** Has the theme of an opened chat read, where none of it is kept. Seldom, and only while connected. */
    void opened(String thread) {
        if (!disposed && thread != null) read(themes.missing(thread, colours.contains(thread)));
    }

    private void read(long id) {
        if (disposed || id <= 0 || session.getAsLong() == 0) return;
        long now = android.os.SystemClock.elapsedRealtime();
        Long before = asked.get(id);
        if (before != null && now - before < ASK_AGAIN_MS) return;
        asked.put(id, now);
        try {
            worker.execute(() -> {
                if (themes.fetch(id)) activity.runOnUiThread(() -> { if (!disposed && changed != null) changed.run(); });
            });
        } catch (RejectedExecutionException closing) { /* The screen is going away. */ }
    }

    /** What lies behind the chat, or null for the plain screen. */
    Drawable backdrop(String thread) {
        // Also for a chat opened before there was a connection, and for a theme chosen while it is open.
        opened(thread);
        ThemeLook look = look(thread);
        if (disposed || look == null || look.background.length == 0 && look.picture.isEmpty()) {
            drop();
            return null;
        }
        if (backdrop == null || shown != look) {
            drop();
            backdrop = new ThemeBackdrop(look, palette.background);
            shown = look;
            activity.getApplicationContext().registerComponentCallbacks(backdrop);
            load(look, backdrop, themes.id(thread, false));
        } else if (!backdrop.showsPicture() && !thread.equals(shownThread)) {
            // Opened again: a picture given up, or left for Data saver, is tried once more.
            load(look, backdrop, themes.id(thread, false));
        }
        shownThread = thread;
        return backdrop;
    }

    private void load(ThemeLook look, ThemeBackdrop into, long id) {
        if (look.picture.isEmpty() || disposed) return;
        View window = activity.getWindow().getDecorView();
        DisplayMetrics screen = activity.getResources().getDisplayMetrics();
        int width = window.getWidth() > 0 ? window.getWidth() : screen.widthPixels;
        int height = window.getHeight() > 0 ? window.getHeight() : screen.heightPixels;
        WindowInsets insets = window.getRootWindowInsets();
        int top = insets == null ? 0 : insets.getSystemWindowInsetTop() / 2;
        File directory = art(activity, account);
        boolean sparing = saver.sparing();
        String address = look.picture;
        try {
            worker.execute(() -> {
                Bitmap made = null;
                boolean gone = false;
                try {
                    byte[] file = ThemeArt.bytes(directory, ThemeArt.name(address), sparing, () -> download(address));
                    // Its address may have run out since the theme was read: the theme brings a new one.
                    gone = file == null && !sparing;
                    if (file != null) made = ThemeBackdrop.compose(look, palette.background, file, width, height);
                } catch (OutOfMemoryError tooLarge) { made = null; }
                if (gone) activity.runOnUiThread(() -> read(id));
                Bitmap composed = made;
                if (composed != null) activity.runOnUiThread(() -> {
                    if (!disposed && into == backdrop) into.show(composed, top, () -> load(look, into, id));
                });
            });
        } catch (RejectedExecutionException closing) { /* The screen is going away. */ }
    }

    private static byte[] download(String address) {
        try { return NativeCatalog.themePictureNative(address); }
        catch (RuntimeException | LinkageError unavailable) { return null; }
    }

    private void drop() {
        if (backdrop == null) return;
        activity.getApplicationContext().unregisterComponentCallbacks(backdrop);
        backdrop = null;
        shown = null;
        shownThread = null;
    }

    /** Asks for the list again. {@code after} runs on the screen's thread, whatever the answer. */
    private void refresh(Runnable after) {
        if (disposed) return;
        if (waiting != null) {
            waiting.add(after);
            return;
        }
        waiting = new ArrayList<>();
        waiting.add(after);
        try {
            worker.execute(() -> {
                themes.fetch();
                activity.runOnUiThread(() -> {
                    List<Runnable> waited = waiting;
                    waiting = null;
                    if (!disposed && waited != null) for (Runnable one : waited) one.run();
                });
            });
        } catch (RejectedExecutionException closing) { waiting = null; }
    }

    /**
     * The list's names by ID for a picker: the kept list at once, and a new one for the next opening. With
     * none kept, the answer is waited for; it is empty when there is none.
     */
    void list(Consumer<Map<Long, String>> ready) {
        Map<Long, String> names = themes.names();
        if (names.isEmpty()) refresh(() -> ready.accept(themes.names()));
        else {
            ready.accept(names);
            refresh(() -> {});
        }
    }

    /** A theme's name behind a dot of its colour. */
    CharSequence row(long id, String name) {
        ChatTheme theme = themes.theme(id);
        return dotted(theme == null ? palette.outgoing : theme.color(palette.dark), name);
    }

    private static CharSequence dotted(int color, String name) {
        SpannableString row = new SpannableString("●  " + name);
        row.setSpan(new ForegroundColorSpan(color), 0, 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        return row;
    }

    /**
     * The picker of this chat's look on this device: the colours of this client, then the server's themes.
     * Themes that arrive while it is up are added below; a list already shown is not moved under a finger.
     */
    AlertDialog devicePicker(String thread, String[] names, int[] values, Runnable changed) {
        List<CharSequence> rows = new ArrayList<>();
        // A colour as a negative position, a theme as its ID.
        List<Long> choices = new ArrayList<>();
        for (int i = 0; i < names.length; i++) {
            rows.add(dotted(values[i], names[i]));
            choices.add(-1L - i);
        }
        for (Map.Entry<Long, String> theme : themes.names().entrySet()) {
            rows.add(row(theme.getKey(), theme.getValue()));
            choices.add(theme.getKey());
        }
        ArrayAdapter<CharSequence> items = new ArrayAdapter<>(activity,
                android.R.layout.simple_list_item_single_choice, rows);
        int checked = -1;
        if (colours.contains(thread)) {
            int own = colours.getInt(thread, 0);
            for (int i = 0; i < values.length; i++) if (values[i] == own) checked = i;
        } else if (themes.picked(thread) > 0) checked = choices.indexOf(themes.picked(thread));
        AlertDialog picker = new ChatQuestion(activity).setTitle("Chat color on this device only")
                .setSingleChoiceItems(items, checked, (d, index) -> {
                    long choice = choices.get(index);
                    if (choice < 0) {
                        themes.pick(thread, 0);
                        colours.edit().putInt(thread, values[(int) (-1 - choice)]).apply();
                    } else {
                        colours.edit().remove(thread).apply();
                        themes.pick(thread, choice);
                    }
                    changed.run();
                    d.dismiss();
                })
                // Drops only this device's choice, so the chat shows what its participants chose.
                .setNeutralButton("Reset to chat theme", (d, i) -> {
                    themes.pick(thread, 0);
                    colours.edit().remove(thread).apply();
                    changed.run();
                })
                .setNegativeButton("Cancel", null).create();
        boolean listed = choices.size() > names.length;
        refresh(() -> {
            if (listed || !picker.isShowing()) return;
            for (Map.Entry<Long, String> theme : themes.names().entrySet()) {
                choices.add(theme.getKey());
                items.add(row(theme.getKey(), theme.getValue()));
            }
        });
        return picker;
    }

    void dispose() {
        disposed = true;
        drop();
        waiting = null;
        worker.shutdown();
    }
}
