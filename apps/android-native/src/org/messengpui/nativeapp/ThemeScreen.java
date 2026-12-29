package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.drawable.Drawable;
import android.util.DisplayMetrics;
import android.view.View;
import android.view.WindowInsets;
import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;
import java.util.function.LongSupplier;
import java.util.function.ToIntFunction;

/**
 * The themes of one inbox: what each chat wears, what {@link ThemeSheet} offers, and the background behind the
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
    /** Pictures and photos, so that they do not wait for the list. Gone while there is nothing to draw. */
    private final ThreadPoolExecutor pictures = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
    /** The most tiles of the picker that are kept. */
    private static final int SMALL_KEPT = 300;
    private final ToIntFunction<String> plain;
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

    ThemeScreen(Activity activity, String account, Palette palette, SharedPreferences colours, LongSupplier session,
            ToIntFunction<String> plain) {
        this.plain = plain;
        pictures.allowCoreThreadTimeOut(true);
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
            @Override public int plain(String thread) { return plain.applyAsInt(thread); }
        });
    }

    private static String preferences(String account) { return "chat-themes-" + account; }

    private static String inbox(Context context, String account) {
        return new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    private static File art(Context context, String account) {
        return new File(context.getCacheDir(), "theme-art-" + account);
    }

    private static File small(Context context, String account) {
        return new File(context.getCacheDir(), "theme-small-" + account);
    }

    /** The person's own photos behind chats. Left out of backups, as the messages are. */
    private static File photos(Context context, String account) {
        return new File(context.getNoBackupFilesDir(), "chat-photos-" + account);
    }

    private static File photo(File directory, long number) { return new File(directory, number + ".jpg"); }

    /** Drops everything kept of themes for this account, at sign-out. */
    static void forget(Context context, String account) {
        context.getSharedPreferences(preferences(account), Context.MODE_PRIVATE).edit().clear().commit();
        new File(context.getNoBackupFilesDir(), "theme-list-" + account + ".tsv").delete();
        new File(context.getNoBackupFilesDir(), "theme-worn-" + account + ".tsv").delete();
        ThemeArt.clear(art(context, account));
        ThemeArt.clear(small(context, account));
        ThemeArt.clear(photos(context, account));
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
        String address = look.picture, photo = look.photo();
        File own = photo == null ? null : new File(photos(activity, account), photo + ".jpg");
        run(() -> {
            Bitmap made = null;
            boolean gone = false;
            try {
                byte[] file = own != null ? ThemeArt.read(own)
                        : ThemeArt.bytes(directory, ThemeArt.name(address), sparing, () -> download(address));
                // Its address may have run out since the theme was read: the theme brings a new one.
                gone = file == null && !sparing && own == null;
                if (file != null) made = ThemeBackdrop.compose(look, palette.background, file, width, height);
            } catch (OutOfMemoryError tooLarge) { made = null; }
            if (gone) activity.runOnUiThread(() -> read(id));
            Bitmap composed = made;
            if (composed != null) activity.runOnUiThread(() -> {
                if (!disposed && into == backdrop) into.show(composed, top, () -> load(look, into, id));
            });
        });
    }

    private static byte[] download(String address) {
        try { return NativeCatalog.themePictureNative(address); }
        catch (RuntimeException | LinkageError unavailable) { return null; }
    }

    /** No chat is open: what lay behind one is let go of, and read again for the next. */
    void leave() { drop(); }

    private void drop() {
        if (backdrop == null) return;
        activity.getApplicationContext().unregisterComponentCallbacks(backdrop);
        backdrop = null;
        shown = null;
        shownThread = null;
    }

    /** Asks for the list again. {@code after} runs on the screen's thread, whatever the answer. */
    void refresh(Runnable after) {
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

    /** The server's themes, in its order, and those that only a chat wears. What is kept: asks nothing. */
    List<ChatTheme> listed() { return new ArrayList<>(themes.list().values()); }

    List<ChatTheme> unlisted() { return themes.unlisted(); }

    ThemeLook look(ChatTheme theme) { return themes.look(theme, palette.dark); }

    /** How a chat looks in one color, or in what it wears with this photo behind it. */
    ThemeLook look(int color) { return ThemeLook.of(null, color, palette.dark, null); }

    ThemeLook withPhoto(String thread) {
        boolean colored = colours.contains(thread);
        ChatTheme theme = colored ? null : themes.theme(themes.id(thread, false));
        return ThemeLook.of(theme, theme == null ? plain.applyAsInt(thread) : 0, palette.dark, "new");
    }

    /** What this device alone has for the chat. The color is null where it has none. */
    Integer ownColor(String thread) { return colours.contains(thread) ? colours.getInt(thread, 0) : null; }

    long ownTheme(String thread) { return colours.contains(thread) ? 0 : themes.picked(thread); }

    boolean ownPhoto(String thread) { return themes.photo(thread) > 0; }

    boolean own(String thread) { return colours.contains(thread) || themes.picked(thread) > 0 || ownPhoto(thread); }

    long everyones(String thread) { return themes.chosenForEveryone(thread); }

    /** A color of the person's own. A photo behind the messages stays. */
    void wear(String thread, int color) {
        themes.pick(thread, 0);
        colours.edit().putInt(thread, color).apply();
    }

    /** A theme on this device only, with its own background in place of a photo. */
    void wear(String thread, ChatTheme theme) {
        colours.edit().remove(thread).apply();
        removePhoto(thread);
        themes.pick(thread, theme.id);
    }

    /** Back to what the chat's participants chose. */
    void reset(String thread) {
        themes.pick(thread, 0);
        colours.edit().remove(thread).apply();
        removePhoto(thread);
    }

    /** Puts a photo behind the chat, as {@link ChatPhoto} made it. {@code done} hears whether it was kept. */
    void wear(String thread, byte[] photo, Consumer<Boolean> done) {
        long number = System.currentTimeMillis();
        File directory = photos(activity, account);
        run(() -> {
            boolean kept = ThemeArt.write(directory, photo(directory, number), photo);
            activity.runOnUiThread(() -> {
                if (disposed) return;
                if (kept) {
                    removePhoto(thread);
                    themes.photo(thread, number);
                }
                done.accept(kept);
            });
        });
    }

    void removePhoto(String thread) {
        long before = themes.photo(thread);
        if (before <= 0) return;
        themes.photo(thread, 0);
        File file = photo(photos(activity, account), before);
        run(file::delete);
    }

    /** The look's background at this size, for a sample of it; null where it has no picture or that cannot be had. */
    void picture(ThemeLook look, byte[] photo, int width, int height, Consumer<Bitmap> ready) {
        File directory = art(activity, account);
        String address = look.picture;
        run(() -> {
            Bitmap made = null;
            try {
                byte[] file = photo != null ? photo : ThemeArt.bytes(directory, ThemeArt.name(address), false, () -> download(address));
                if (file != null) made = ThemeBackdrop.compose(look, palette.background, file, width, height);
            } catch (OutOfMemoryError tooLarge) { made = null; }
            Bitmap composed = made;
            activity.runOnUiThread(() -> { if (!disposed) ready.accept(composed); });
        });
    }

    /**
     * The same as small as a tile of the picker. These are kept apart from the large ones and there are more of them.
     * Data saver leaves out those that are not kept.
     */
    void small(ThemeLook look, int width, int height, Consumer<Bitmap> ready) {
        File directory = small(activity, account);
        String address = look.picture, name = ThemeArt.name(address) + (palette.dark ? "-dark" : "");
        File whole = new File(art(activity, account), ThemeArt.name(address));
        boolean sparing = saver.sparing();
        run(() -> {
            Bitmap made = null;
            try {
                byte[] file = ThemeArt.bytes(directory, name, SMALL_KEPT, sparing && !whole.isFile(), () -> {
                    byte[] kept = ThemeArt.read(whole), large = kept != null ? kept : download(address);
                    Bitmap drawn = large == null ? null : ThemeBackdrop.compose(look, palette.background, large, width, height);
                    if (drawn == null) return null;
                    java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
                    drawn.compress(Bitmap.CompressFormat.JPEG, 85, out);
                    return out.toByteArray();
                });
                android.graphics.BitmapFactory.Options options = new android.graphics.BitmapFactory.Options();
                options.inPreferredConfig = Bitmap.Config.RGB_565;
                if (file != null) made = android.graphics.BitmapFactory.decodeByteArray(file, 0, file.length, options);
            } catch (OutOfMemoryError tooLarge) { made = null; }
            Bitmap drawn = made;
            activity.runOnUiThread(() -> { if (!disposed) ready.accept(drawn); });
        });
    }

    private void run(Runnable work) {
        try { pictures.execute(work); }
        catch (RejectedExecutionException closing) { /* The screen is going away. */ }
    }

    void dispose() {
        disposed = true;
        drop();
        waiting = null;
        worker.shutdown();
        pictures.shutdown();
    }
}
