package org.messengpui.nativeapp;

import android.app.Person;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.PersistableBundle;
import android.os.SystemClock;
import java.io.File;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Publishes the recent chats as long-lived conversation shortcuts, which Android also offers as share
 * targets and uses for conversation notifications. {@link ShortcutSync} decides; this talks to Android.
 * Nothing here logs a name or an ID. Everything but {@link #clear} runs off the main thread.
 */
final class ChatShortcuts {
    static final String CATEGORY = "org.messengpui.nativeapp.category.CHAT_SHARE";
    private static final String PICTURE = "picture";
    private static final int CANVAS = ChatMedia.AVATAR_EDGE * 3 / 2;
    /** Held for every change to the system's shortcuts, never while reading the inbox. */
    private static final Object CHANGES = new Object(), RUNS = new Object();
    private static final ShortcutSync.Gate GATE = new ShortcutSync.Gate();
    private static final ExecutorService LATER = Executors.newSingleThreadExecutor();
    /** Moves when shortcuts are taken away, so that an older run publishes nothing. */
    private static volatile long generation;

    private ChatShortcuts() {}

    /** From the sync thread, after it read the inbox. Looks again only when something moved. */
    static void refresh(Context context, String account) {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (!live(now, account)) return;
        boolean previews = new ChatAlerts(context, account).previews();
        synchronized (RUNS) {
            if (!GATE.due(account + ':' + previews + ':' + now.inboxSignature + ':' + now.directory,
                    SystemClock.elapsedRealtime())) return;
            try { ShortcutSync.run(new Android(context.getApplicationContext(), account, now.handle), account); }
            catch (RuntimeException | LinkageError unavailable) { GATE.reset(); }
        }
    }

    /** Sign-out, a lost session or hidden previews: nothing with a name or picture stays. */
    static void clear(Context context) {
        ++generation;
        remove(context, null);
        synchronized (RUNS) { GATE.reset(); }
    }

    /** {@link #clear} from the main thread. */
    static void clearLater(Context context) {
        ++generation;
        Context app = context.getApplicationContext();
        LATER.execute(() -> clear(app));
    }

    /** A chat was deleted, left or blocked here. */
    static void drop(Context context, String account, String thread) {
        ++generation;
        Context app = context.getApplicationContext();
        LATER.execute(() -> remove(app, Collections.singletonList(ShortcutSync.id(account, thread))));
    }

    /** Has the system know this chat, which it asks for before the chat can float. Reads the inbox. */
    static boolean ensure(Context context, String account, String thread, String name) {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (Build.VERSION.SDK_INT < 30 || !live(now, account)) return false;
        try {
            Android port = new Android(context.getApplicationContext(), account, now.handle);
            if (port.manager == null) return false;
            String id = ShortcutSync.id(account, thread);
            for (ShortcutInfo one : held(port.manager)) if (one.getId().equals(id)) return true;
            ShortcutInfo info = port.info(new ShortcutSync.Chat(thread, name == null || name.isEmpty() ? "Chat" : name,
                    port.picture(thread)), 0);
            synchronized (CHANGES) {
                if (generation != port.began || !port.previews()) return false;
                port.manager.pushDynamicShortcut(info);
            }
            return true;
        } catch (RuntimeException | LinkageError unavailable) { return false; }
    }

    /** Reads the inbox. */
    static boolean writable(String inboxPath, String account, String thread) {
        try {
            NativeSendFlow.Kind route = NativeSessionSender.kind(
                    NativeWebSession.sendKindNative(inboxPath, account, thread));
            return route.sends() && !(route == NativeSendFlow.Kind.PLAIN
                    && NotificationReplies.leftGroup(inboxPath, account, thread));
        } catch (RuntimeException | LinkageError unreadable) {
            return false;
        }
    }

    private static boolean live(MessengerSyncState.Snapshot now, String account) {
        return now.phase == MessengerSyncState.Phase.RUNNING && now.handle != 0 && account != null
                && account.equals(now.account) && !MessengerSyncState.signingOut;
    }

    /** Null takes away all of them. */
    private static void remove(Context context, List<String> ids) {
        synchronized (CHANGES) {
            try {
                ShortcutManager manager = context.getSystemService(ShortcutManager.class);
                if (manager == null) return;
                List<ShortcutInfo> held = held(manager);
                List<String> chosen = new ArrayList<>(), pinned = new ArrayList<>();
                List<ShortcutInfo> blank = new ArrayList<>();
                for (ShortcutInfo info : held) {
                    if (ids != null && !ids.contains(info.getId())) continue;
                    chosen.add(info.getId());
                    if (!info.isPinned()) continue;
                    // A pinned icon stays on the home screen: take its name and picture, then disable it.
                    pinned.add(info.getId());
                    blank.add(new ShortcutInfo.Builder(context, info.getId()).setShortLabel("Pigeon")
                            .setLongLabel("Pigeon")
                            .setIcon(Icon.createWithResource(context, android.R.drawable.stat_notify_chat))
                            .setExtras(new PersistableBundle()).build());
                }
                // A cached shortcut may not be listed below Android 11; ask for the named ones anyway.
                if (ids != null) for (String id : ids) if (!chosen.contains(id)) chosen.add(id);
                if (chosen.isEmpty()) return;
                if (!blank.isEmpty()) {
                    try { manager.updateShortcuts(blank); }
                    catch (RuntimeException refused) { /* Still disabled below. */ }
                    manager.disableShortcuts(pinned, "This chat is not available");
                }
                manager.removeDynamicShortcuts(chosen);
                if (Build.VERSION.SDK_INT >= 30) manager.removeLongLivedShortcuts(chosen);
            } catch (RuntimeException unavailable) {
                // A locked or broken shortcut service. The next run asks again.
            }
        }
    }

    /** Disabled ones were already stripped. */
    private static List<ShortcutInfo> held(ShortcutManager manager) {
        List<ShortcutInfo> all = new ArrayList<>();
        if (Build.VERSION.SDK_INT >= 30) {
            all.addAll(manager.getShortcuts(ShortcutManager.FLAG_MATCH_DYNAMIC
                    | ShortcutManager.FLAG_MATCH_PINNED | ShortcutManager.FLAG_MATCH_CACHED));
        } else {
            all.addAll(manager.getDynamicShortcuts());
            for (ShortcutInfo info : manager.getPinnedShortcuts()) if (!info.isDynamic()) all.add(info);
        }
        for (int i = all.size() - 1; i >= 0; i--) if (!all.get(i).isEnabled()) all.remove(i);
        return all;
    }

    private static final class Android implements ShortcutSync.Port {
        private final Context context;
        private final String account, inboxPath;
        private final long session, began = generation;
        private final AvatarDisk disk;
        private final ShortcutManager manager;

        Android(Context context, String account, long session) {
            this.context = context;
            this.account = account;
            this.session = session;
            inboxPath = new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getAbsolutePath();
            disk = new AvatarDisk(context.getCacheDir(), account);
            manager = context.getSystemService(ShortcutManager.class);
        }

        @Override public boolean previews() { return new ChatAlerts(context, account).previews(); }

        @Override public List<ShortcutSync.Chat> recent() {
            try {
                NativeInbox.Page page = NativeInbox.readThreadMetas(inboxPath, account, null, 20).get();
                if (page == null || !page.isSuccess()) return null;
                List<ShortcutSync.Chat> chats = new ArrayList<>();
                for (NativeInbox.Message row : page.messages) {
                    String name = row.title == null ? "" : row.title.trim();
                    chats.add(new ShortcutSync.Chat(row.threadId, name.isEmpty() ? "Chat" : name, 0));
                }
                return chats;
            } catch (InterruptedException stopping) {
                Thread.currentThread().interrupt();
                return null;
            } catch (java.util.concurrent.ExecutionException unreadable) {
                return null;
            }
        }

        @Override public boolean writable(String thread) {
            return ChatShortcuts.writable(inboxPath, account, thread);
        }

        @Override public long picture(String thread) {
            long version = NativeWebSession.avatarVersionNative(session, thread);
            AvatarDisk.Entry saved = disk.read(thread, version);
            return saved == null ? 0 : version;
        }

        @Override public int limit() { return manager == null ? 0 : manager.getMaxShortcutCountPerActivity(); }

        @Override public List<ShortcutSync.Held> held() {
            if (manager == null) return null;
            List<ShortcutSync.Held> held = new ArrayList<>();
            for (ShortcutInfo info : ChatShortcuts.held(manager)) {
                PersistableBundle extras = info.getExtras();
                CharSequence name = info.getShortLabel();
                held.add(new ShortcutSync.Held(info.getId(), name == null ? "" : name.toString(),
                        extras == null ? 0 : extras.getLong(PICTURE), info.isDynamic()));
            }
            return held;
        }

        @Override public void remove(List<String> ids) { ChatShortcuts.remove(context, ids); }

        @Override public void publish(List<ShortcutSync.Chat> chats) {
            // False while the system limits a background app: the next run tries again.
            if (manager == null || manager.isRateLimitingActive()) return;
            List<ShortcutInfo> infos = new ArrayList<>(chats.size());
            List<String> ids = new ArrayList<>(chats.size());
            for (ShortcutSync.Chat chat : chats) {
                infos.add(info(chat, infos.size()));
                ids.add(ShortcutSync.id(account, chat.thread));
            }
            synchronized (CHANGES) {
                if (generation != began || !live(MessengerSyncState.get(), account) || !previews()) return;
                if (!ids.isEmpty()) manager.enableShortcuts(ids);
                manager.setDynamicShortcuts(infos);
            }
        }

        private ShortcutInfo info(ShortcutSync.Chat chat, int rank) {
            Intent open = new Intent(context, WebSessionStatusActivity.class).setAction(Intent.ACTION_VIEW)
                    .setData(Uri.fromParts("messengpui", "thread/" + chat.thread, null))
                    .putExtra(WebSessionStatusActivity.EXTRA_THREAD, chat.thread)
                    .putExtra(WebSessionStatusActivity.EXTRA_ACCOUNT, account)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            PersistableBundle extras = new PersistableBundle();
            extras.putLong(PICTURE, chat.picture);
            ShortcutInfo.Builder builder = new ShortcutInfo.Builder(context, ShortcutSync.id(account, chat.thread))
                    .setShortLabel(chat.name).setLongLabel(chat.name).setIcon(icon(chat)).setIntent(open)
                    .setRank(rank).setExtras(extras).setCategories(Collections.singleton(CATEGORY));
            if (Build.VERSION.SDK_INT >= 29)
                builder.setLongLived(true).setPerson(new Person.Builder().setName(chat.name).setKey(chat.thread).build());
            return builder.build();
        }

        /** The saved picture, or initials. The launcher's mask shows the middle two thirds. */
        private Icon icon(ShortcutSync.Chat chat) {
            Bitmap picture = null;
            AvatarDisk.Entry saved = disk.read(chat.thread, chat.picture);
            if (saved != null) {
                picture = WebChatTools.sample(saved.jpeg, ChatMedia.AVATAR_EDGE);
                Arrays.fill(saved.jpeg, (byte) 0);
            }
            Bitmap out = Bitmap.createBitmap(CANVAS, CANVAS, Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(out);
            canvas.drawColor(0xff5f6b7a);
            Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
            if (picture != null) {
                int inset = CANVAS / 6;
                canvas.drawBitmap(picture, null, new Rect(inset, inset, CANVAS - inset, CANVAS - inset), paint);
                picture.recycle();
            } else {
                paint.setColor(0xffffffff);
                paint.setTextAlign(Paint.Align.CENTER);
                paint.setTextSize(CANVAS / 4f);
                canvas.drawText(NewMessageFlow.initials(chat.name), CANVAS / 2f,
                        CANVAS / 2f - (paint.ascent() + paint.descent()) / 2, paint);
            }
            return Icon.createWithAdaptiveBitmap(out);
        }
    }
}
