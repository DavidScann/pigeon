package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Notification;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.function.Consumer;
import java.util.function.LongConsumer;

/** A separate package with no permissions, real inbox reader and a sender that always refuses. */
public final class ChatFixtureActivity extends Activity {
    private NativeInboxView view;
    private WebChatTools features;
    private static final Object SEED = new Object();
    private String path;
    private boolean resumed;
    /** The media viewer as it was before a turn. */
    private ViewerKept kept;
    /** A photo that was in the editor before a turn. */
    private PhotoDraft keptPhoto;
    /** The open chat and its details screen before a rotation. */
    private NativeInboxController.SavedState keptInbox;
    private String keptDetails;
    /** Settings, and what its made-up switches are set to. */
    private SettingsScreen settings;
    private boolean keptSettings, sending, sharing, previews = true;

    private static final class Turned {
        final ViewerKept viewer;
        PhotoDraft photo;
        final NativeInboxController.SavedState inbox;
        final String details;
        final boolean settings, sending, sharing, previews;
        Turned(ViewerKept viewer, NativeInboxController.SavedState inbox, String details, boolean settings,
                boolean sending, boolean sharing, boolean previews) {
            this.settings = settings;
            this.sending = sending;
            this.sharing = sharing;
            this.previews = previews;
            this.viewer = viewer;
            this.inbox = inbox;
            this.details = details;
        }
    }
    /** Tells the open screens that the saved file changed. The test moves rows with sqlite3 first:
     * {@code adb shell am broadcast -a org.messengpui.chatfixture.CHANGED -p org.messengpui.chatfixture} */
    private final android.content.BroadcastReceiver changed = new android.content.BroadcastReceiver() {
        @Override public void onReceive(android.content.Context context, Intent intent) {
            if (CALL.equals(intent.getAction())) call(String.valueOf(intent.getStringExtra("is")));
            else if (STORY.equals(intent.getAction())) story();
            else if (LIVE.equals(intent.getAction())) goLive(intent.getStringExtra("thread"),
                    intent.getStringExtra("reaction"), intent.getBooleanExtra("mention", false));
            else if (path != null) NativeInbox.Changes.publish(path, "7");
        }
    };
    /** Stands in for a running session, for links and bubbles. No session has its handle, so nothing can be sent or fetched.
     * With a chat it also posts one made-up message:
     * {@code adb shell am broadcast -a org.messengpui.chatfixture.LIVE --es thread 700 -p org.messengpui.chatfixture},
     * a made-up reaction with {@code --es reaction} and an emoji, or a mention with {@code --ez mention true}. */
    private static final String LIVE = "org.messengpui.chatfixture.LIVE";
    /**
     * The green bar of a call that is only pretended:
     * {@code adb shell am broadcast -a org.messengpui.chatfixture.CALL --es is rings -p org.messengpui.chatfixture},
     * or {@code calling}, {@code talking} and {@code over}. One that goes on is told every second, as by the call itself.
     * With {@code group}, {@code many} or {@code alone} it is the screen of a group's call, with made-up people, which
     * {@code ended} says goodbye on.
     */
    private static final String CALL = "org.messengpui.chatfixture.CALL";
    /** Two people's stories, whose pictures cannot be loaded: {@code adb shell am broadcast -a org.messengpui.chatfixture.STORY -p org.messengpui.chatfixture} */
    private static final String STORY = "org.messengpui.chatfixture.STORY";
    private final android.os.Handler pretended = new android.os.Handler(android.os.Looper.getMainLooper());

    private void story() {
        java.util.List<Stories.Person> people = new java.util.ArrayList<>();
        for (String name : new String[] {"Morgan", "Maya"}) {
            Stories.Person one = new Stories.Person(name, name, true, false);
            one.cards = new java.util.ArrayList<>();
            for (int i = 0; i < 2; i++) one.cards.add(new Stories.Card(name + i, System.currentTimeMillis() / 1000 - 3_600, false, false, "photo", "", "", -1, ""));
            people.add(one);
        }
        StoryScreen.show(this, people, people.get(0), work -> new Thread(work).start(), new StoryScreen.Host() {
            @Override public long handle() { return 0; }
            @Override public void face(TextView view, String person) {}
            @Override public void message(Stories.Person person) {}
            @Override public boolean sending() { return false; }
            @Override public void note(String text) {}
            @Override public void removed() {}
        }, () -> {});
    }

    private CallStage party;
    private CallPeople list;
    private String[] said = {};
    private ChatManageFlow.Chat hikers;

    /** The call of a made-up group: "group" has 3 people, a number so many, "alone" nobody yet, "ended" says goodbye. */
    private void party(String is) {
        if (party == null || !party.isAttachedToWindow()) {
            getWindow().setStatusBarColor(0);
            getWindow().setNavigationBarColor(0);
            getWindow().getDecorView().setSystemUiVisibility(android.view.View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | android.view.View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | android.view.View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
            party = new CallStage(this, "Weekend hikers", null, true, () -> {});
            party.key(ChatHeaderIcon.Icon.SPEAKER, "Speaker", CallStage.KEY, key -> {});
            party.key(ChatHeaderIcon.Icon.MIC_OFF, "Mute", CallStage.KEY, key -> {});
            party.key(ChatHeaderIcon.Icon.HANG_UP, "End call", CallStage.RED, key -> party.farewell("Call ended"));
            party.choosesPeople = () -> {
                list = new CallPeople(this, new CallPeople.Host() {
                    @Override public android.graphics.Bitmap face(String person) { return null; }
                    @Override public void ring(String[] people) { rung(people); }
                });
                showParty();
                android.app.Dialog sheet = AttachSheet.showWhole(this, Palette.DARK, getResources().getDisplayMetrics().density, list);
                FullScreen.underNavigation(sheet.getWindow(), Palette.DARK);
                sheet.setOnDismissListener(gone -> list = null);
            };
            setContentView(party);
        }
        if (is.equals("ended")) { party.farewell("Call ended"); return; }
        String[] names = {"Maya Chen", "Mo", "Priya Natarajan-Whitfield", "Sam", "", "Alex Kim", "Noor", "Jules", "Kenji", "Ada", "Björn", "Đức"};
        int many = is.equals("alone") ? 0 : is.equals("group") ? 3 : is.equals("many") ? 24 : Integer.parseInt(is), all = Math.max(many + 4, 12);
        String[] chat = new String[15 + 4 * all];
        said = new String[2 * many];
        java.util.Arrays.fill(chat, "");
        chat[1] = "2";
        chat[5] = chat[6] = "0";
        for (int i = 0; i < all; i++) {
            chat[15 + 4 * i] = String.valueOf(31 + i);
            chat[16 + 4 * i] = i < names.length ? names[i] : names[i % 4] + " " + i;
            if (i >= many) continue;
            said[2 * i] = chat[15 + 4 * i];
            said[2 * i + 1] = i == 1 ? "1" : i == 2 ? "2" : "0";
        }
        hikers = ChatManageFlow.Chat.parse(chat);
        showParty();
    }

    private void rung(String[] people) {
        String[] more = java.util.Arrays.copyOf(said, said.length + 2 * people.length);
        for (int i = 0; i < people.length; i++) { more[said.length + 2 * i] = people[i]; more[said.length + 2 * i + 1] = "2"; }
        said = more;
        showParty();
    }

    private void showParty() {
        String[] absent = CallParty.absent(hikers, "0", said);
        party.crowd(CallParty.guests(said, hikers), new java.util.HashMap<>());
        party.asks(true, absent.length == 0 ? null : () -> rung(absent));
        boolean alone = CallParty.alone(said);
        party.say(!alone ? CallParty.line(said, "1:05") : CallParty.waits(said));
        party.waiting(alone);
        if (list != null) list.show(CallParty.everyone(hikers, "0", said), absent);
    }

    private void call(String is) {
        pretended.removeCallbacksAndMessages(null);
        if (is.matches("group|many|alone|ended|\\d+")) { party(is); return; }
        if (is.equals("rings")) CallBar.ring(new Intent(this, ChatFixtureActivity.class).setData(android.net.Uri.parse("pigeon-test:call")),
                "Morgan", false, System.currentTimeMillis() + 60_000);
        else CallBar.quiet();
        long since = is.equals("talking") ? System.currentTimeMillis() - 65_000 : 0;
        boolean on = is.equals("talking") || is.equals("calling");
        if (!on) { CallBar.tell(this, false, null, 0, false); return; }
        new Runnable() {
            @Override public void run() { CallBar.tell(ChatFixtureActivity.this, true, "Morgan", since, false); pretended.postDelayed(this, 1_000); }
        }.run();
    }

    private final LockGate gate = new LockGate(this, this::hideChats, () -> { if (path != null) ready(path); },
            () -> moveTaskToBack(true));

    private void goLive(String thread, String reaction, boolean mention) {
        MessengerSyncState.set(new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING, 1, "7", null, false));
        if (thread == null) return;
        Context app = getApplicationContext();
        new Thread(() -> {
            MessageNotifier.ensureChannels(app);
            MessageNotifier.bind(app, "7");
            ChatShortcuts.refresh(app, "7");
            long now = System.currentTimeMillis();
            ChatAlerts alerts = new ChatAlerts(app, "7");
            // Reply and Like are offered. Without a session neither can leave the phone.
            if (reaction == null) MessageNotifier.post(app, "7", alerts, java.util.Collections.singletonList(
                    new NotificationPlanner.Notice("live-" + now, thread, "8", "synthetic notice", now, "Sample chat",
                            "Sample", 0, mention)), true);
            else MessageNotifier.react(app, "7", alerts, now, new ReactionNews.Row(now, "live-mine", thread, "8", reaction,
                    now, NativeInbox.KIND_IMAGE, "Sample chat", "Sample").notice(), true);
        }, "sample-notice").start();
    }

    private void hideChats() {
        if (settings != null) settings.dismiss();
        if (keptPhoto != null) keptPhoto.release();
        keptPhoto = null;
        if (view == null) return;
        keptInbox = view.saveState();
        keptDetails = features.detailsThread();
        view.dispose();
        view = null;
        features = null;
        setContentView(new android.view.View(this));
    }

    // Earlier installed demos may have an older files/inbox.sqlite without
    // participants. Preserve it and seed the signed-in layout independently.
    private Path seed(Path directory) throws Exception {
        Path db = directory.resolve("web-inbox-7.sqlite");
        synchronized (SEED) {
            if (Files.notExists(db)) {
                Path stage = Files.createTempFile(directory, "synthetic-", ".tmp");
                try (InputStream in = getAssets().open("inbox.sqlite")) {
                    Files.copy(in, stage, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
                    Files.move(stage, db);
                } finally { Files.deleteIfExists(stage); }
            }
        }
        return db;
    }

    /** Upgrade the bundled sample once. Keep the old read-only seed, drafts
     * and Keystore files. Later launches reuse exactly the same database. */
    private Path interactiveSeed() throws Exception {
        Path directory = getNoBackupFilesDir().toPath();
        synchronized (SEED) {
            Path old = directory.resolve("web-inbox-7.sqlite");
            Path original = directory.resolve("inbox-before-shared-media.sqlite");
            if (Files.notExists(original)) {
                if (Files.exists(old)) Files.move(old, original);
                else Files.createFile(original);
            }
            return seed(directory);
        }
    }

    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        DarkMode.attach(this, base);
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Turned turned = (Turned) getLastNonConfigurationInstance();
        if (turned != null) {
            kept = turned.viewer;
            keptPhoto = turned.photo;
            keptInbox = turned.inbox;
            keptDetails = turned.details;
            keptSettings = turned.settings;
            sending = turned.sending;
            sharing = turned.sharing;
            previews = turned.previews;
        }
        android.content.IntentFilter filter = new android.content.IntentFilter("org.messengpui.chatfixture.CHANGED");
        filter.addAction(LIVE);
        filter.addAction(CALL);
        filter.addAction(STORY);
        if (android.os.Build.VERSION.SDK_INT >= 33) registerReceiver(changed, filter, RECEIVER_EXPORTED);
        else registerReceiver(changed, filter);
        CallBar.over(getWindow());
        new Thread(() -> {
            String stage = "fixture";
            try {
                String path = interactiveSeed().toString();
                StickerRecents.Entry[] catalog=NativeInbox.stickerRefsNative(path,"7",true,new String[0]);
                StickerRecents.Entry[] recent=NativeInbox.stickerRefsNative(path,"7",false,new String[0]);
                if (catalog==null || recent==null || catalog.length!=3 || recent.length!=5 || !recent[0].encrypted
                        || !recent[0].id.equals("sample-sticker-4")) throw new IllegalStateException();
                android.util.Log.i("OfflineChatCheck","PASS sticker history, withdrawal and catalog filter");
                NativeInbox.Reaction[] saved = NativeInbox.reactionPeopleNative(path, "7", "state-thread", "m3", null, null);
                if (saved == null || saved.length != 3 || !"😂".equals(saved[0].emoji) || !"You".equals(saved[0].who("7")))
                    throw new IllegalStateException();
                android.util.Log.i("OfflineChatCheck","PASS reaction people and viewer choice");
                NativeInbox.Message[] pins = NativeInbox.pinsNative(path, "7", "700");
                String[] counts = NativeInbox.reactionCountsNative(path, "7", "700", "e2");
                if (pins == null || pins.length != 2 || !pins[0].senderId.isEmpty() || !"e2".equals(pins[1].id)
                        || counts == null || !"81".equals(counts[0])) throw new IllegalStateException();
                android.util.Log.i("OfflineChatCheck","PASS pinned messages and many reactions");
                // Only the synthetic package's own no-backup directory and Keystore.
                java.util.Arrays.fill(NativeE2eeKey.loadOrCreate(
                        NativeSessionStore.forE2eeDeviceKey(getApplicationContext(), "7"), "7"), (byte)0);
                runOnUiThread(() -> ready(path));
                stage = "draft";
                checkDraft();
                stage = "shares";
                checkShare();
                stage = "notifications";
                Reminder item = new Reminder("7", "state-thread", "m1", System.currentTimeMillis());
                Notification reminder = ReminderReceiver.notification(this, item, java.util.UUID.randomUUID().toString());
                if (reminder.contentIntent == null || reminder.visibility != Notification.VISIBILITY_SECRET
                        || !Notification.CATEGORY_REMINDER.equals(reminder.category)
                        || !ReminderReceiver.present(this, item) || ReminderReceiver.present(this,
                                new Reminder("7", "state-thread", "m2", item.at))) throw new IllegalStateException();
                android.util.Log.i("OfflineChatCheck", "PASS private reminder, saved and withdrawn targets");
                // With app lock on, Reply opens the app, which this check does not expect.
                if (!LockGate.on(this)) checkNotifications(path);
                stage = "photo quality";
                checkPhotoQuality();
                stage = "GIF 128";
                checkGif(128, 128, 1000);
                stage = "GIF 640";
                checkGif(640, 480, 1000);
                stage = "GIF 192";
                checkGif(192, 192, 770);
                android.util.Log.i("OfflineChatCheck", "PASS protected draft and three GIF conversions");
            } catch (Exception failed) {
                android.util.Log.e("OfflineChatCheck", "FAIL " + stage + " " + failed.getClass().getSimpleName()
                        + " at " + failed.getStackTrace()[0].getLineNumber());
                runOnUiThread(() -> {
                    if (isDestroyed() || isFinishing()) return;
                    if (view != null) { view.dispose(); view = null; }
                    TextView label = new TextView(this);
                    label.setText("Fixture unavailable");
                    setContentView(label);
                });
            }
        }, "fixture-loader").start();
    }

    /** Exercise Android's parcel and ClipData implementations without a session or another app. */
    private void checkShare() throws Exception {
        Uri one = Uri.parse("content://photos/first"), two = Uri.parse("content://photos/second");
        java.util.ArrayList<Uri> pair = new java.util.ArrayList<>(java.util.Arrays.asList(one, two));
        Intent intent = new Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, pair);
        ClipData clip = ClipData.newRawUri("one", one);
        clip.addItem(new ClipData.Item(two));
        intent.setClipData(clip);
        if (!pair.equals(ShareActivity.files(intent))) throw new IllegalStateException();
        intent.removeExtra(Intent.EXTRA_STREAM);
        if (!pair.equals(ShareActivity.files(intent))) throw new IllegalStateException();
        intent.setAction(Intent.ACTION_SEND);
        if (ShareActivity.files(intent) != null) throw new IllegalStateException();
        intent.setClipData(null);
        intent.putExtra(Intent.EXTRA_STREAM, one);
        if (!java.util.Collections.singletonList(one).equals(ShareActivity.files(intent))) throw new IllegalStateException();
        intent.putExtra(Intent.EXTRA_STREAM, "wrong type");
        if (ShareActivity.files(intent) != null) throw new IllegalStateException();
        intent.removeExtra(Intent.EXTRA_STREAM);
        if (!ShareActivity.files(intent).isEmpty() || ShareActivity.files(new Intent(Intent.ACTION_VIEW)) != null)
            throw new IllegalStateException();
        try (ShareSpool spool = new ShareSpool(new java.io.File(getCacheDir(), "test-batch"))) {
            for (int i = 0; i < ShareInput.MAX_FILES; ++i) spool.add(new byte[]{(byte) i, 2, 3});
            for (int i = spool.count() - 1; i >= 0; --i)
                if (spool.read(i)[0] != i) throw new IllegalStateException();
        }
        android.util.Log.i("OfflineChatCheck", "PASS share streams, ClipData and 30 cached files");
    }

    private void checkDraft() throws Exception {
        // Each test gets a private directory. Never modify the open editor's draft.
        Path folder = Files.createTempDirectory(getNoBackupFilesDir().toPath(), "draft-test-");
        String dir = folder.toString();
        int route = NativeWebSession.SEND_ENCRYPTED;
        byte[] key = NativeE2eeKey.loadOrCreate(NativeSessionStore.forE2eeDeviceKey(getApplicationContext(), "7"), "7");
        try {
            Path db = seed(folder);
            if (NativeWebSession.sendKindNative(db.toString(), "7", "state-thread") != route)
                throw new IllegalStateException();
            if (NativeWebSession.draftNative(dir,"7",key,route,"state-thread","fixture","m1",null) == null)
                throw new java.io.IOException();
            String[] saved = NativeWebSession.draftNative(dir,"7",key,route,"state-thread",null,null,null);
            if (saved == null || !"fixture".equals(saved[0]) || !"m1".equals(saved[1])
                    || !"synthetic oranges".equals(saved[2])) throw new IllegalStateException();
            if (!"fixture".equals(NativeWebSession.draftPreviewNative(dir,"7",key,route,"state-thread"))
                    || NativeWebSession.draftPreviewNative(dir,"7",key,NativeWebSession.SEND_PLAIN,"state-thread") != null)
                throw new IllegalStateException();
            if (NativeWebSession.draftNative(dir,"7",key,route,"state-thread","","m4",null)==null
                    || !"🎤 Voice message".equals(NativeWebSession.draftNative(dir,"7",key,route,"state-thread",null,null,null)[2]))
                throw new IllegalStateException();
            if (NativeWebSession.draftNative(dir,"7",key,route,"state-thread","",null,null) == null
                    || NativeWebSession.draftPreviewNative(dir,"7",key,route,"state-thread") != null)
                throw new java.io.IOException();
            android.util.Log.i("OfflineChatCheck", "PASS draft save, read, quote, route, preview and clear");
        } finally {
            java.util.Arrays.fill(key, (byte)0);
            try (java.nio.file.DirectoryStream<Path> entries = Files.newDirectoryStream(folder)) {
                for (Path file : entries) Files.deleteIfExists(file);
            }
            Files.deleteIfExists(folder);
        }
    }

    /** Check Android's notification objects without posting or invoking any action. */
    private void checkNotifications(String path) throws Exception {
        String[] active = {"m1","m2","m3","p1"};
        String hidden = NativeNotify.snapshotNative(path, "7", active, 0, 0, 20, false);
        org.json.JSONObject result = new org.json.JSONObject(hidden);
        if (result.getJSONArray("active").length() != 2 || result.getJSONArray("messages").length() < 4
                || hidden.contains("body") || hidden.contains("title") || hidden.contains("sender_name")
                || hidden.contains("kind")) throw new IllegalStateException();
        java.util.List<NotificationPlanner.Notice> sample = java.util.Collections.singletonList(
                new NotificationPlanner.Notice("m1","state-thread","8","fixture",10,"Team","Ada"));
        Notification message = MessageNotifier.message(this,"7","state-thread",
                NoticeContent.of(sample,null,"7",true),null,true,"alert-1","reply-1","m1");
        Notification generic = MessageNotifier.message(this,"7","state-thread",
                NoticeContent.of(sample,null,"7",false),null,false,"alert-2",null,"m1");
        if (message.deleteIntent == null || message.contentIntent == null || message.publicVersion == null
                || message.deleteIntent.equals(generic.deleteIntent)
                || message.visibility != Notification.VISIBILITY_PRIVATE
                || (message.flags & Notification.FLAG_ONLY_ALERT_ONCE) == 0
                || (generic.flags & Notification.FLAG_ONLY_ALERT_ONCE) != 0
                || !message.extras.containsKey(Notification.EXTRA_MESSAGES)
                || generic.extras.containsKey(Notification.EXTRA_MESSAGES)
                || !"New message".contentEquals(message.publicVersion.extras.getCharSequence(Notification.EXTRA_TEXT))
                || !"New message".contentEquals(generic.extras.getCharSequence(Notification.EXTRA_TEXT)))
            throw new IllegalStateException();
        // Reply takes typed text and, from Android 12, an unlocked device. A hidden preview has none.
        if (message.actions.length != 2 || generic.actions.length != 1 || generic.actions[0].getRemoteInputs() != null
                || message.actions[0].getRemoteInputs() == null || message.actions[0].getRemoteInputs().length != 1
                || android.os.Build.VERSION.SDK_INT >= 31 && !message.actions[0].isAuthenticationRequired()
                || message.publicVersion.actions != null && message.publicVersion.actions.length != 0)
            throw new IllegalStateException();
        Notification summary = MessageNotifier.summary(this);
        if ((summary.flags & Notification.FLAG_GROUP_SUMMARY) == 0 || !summary.getGroup().equals(message.getGroup())
                || summary.getGroupAlertBehavior() != Notification.GROUP_ALERT_CHILDREN
                || !"New messages".contentEquals(summary.extras.getCharSequence(Notification.EXTRA_TEXT)))
            throw new IllegalStateException();
        CallPlanner.Ring sampleCall = new CallPlanner.Ring("sample-call", 0, true, "state-thread");
        Notification ring = MessageNotifier.incomingCall(this,sampleCall,"Team","8",55000,null,false,true);
        Notification absent = MessageNotifier.incomingCall(this,sampleCall,"Team","8",5000,null,false,false);
        android.content.Intent own = CallActivity.incoming(this,"1","state-thread","8","Team","sample-call",0,false);
        Notification here = MessageNotifier.incomingCall(this,sampleCall,"Team","8",5000,own,false,true);
        Notification busy = MessageNotifier.incomingCall(this,sampleCall,"Team","8",5000,own,true,true);
        if (here.fullScreenIntent == null || here.contentIntent == null
                || (busy.flags & Notification.FLAG_INSISTENT) != 0 || (here.flags & Notification.FLAG_INSISTENT) == 0
                || busy.getChannelId().equals(here.getChannelId())
                || busy.actions.length != 1 || busy.fullScreenIntent != null || busy.contentIntent != null) throw new IllegalStateException();
        Notification missed = MessageNotifier.missedCall(this,new CallPlanner.Missed("sample-call",true,"state-thread"),"Team");
        if (!Notification.CATEGORY_CALL.equals(ring.category) || ring.actions.length != 2 || ring.contentIntent == null
                || ring.deleteIntent == null || ring.getTimeoutAfter()!=55000 || (ring.flags & Notification.FLAG_INSISTENT)==0
                || absent.actions.length != 1 || absent.contentIntent != null || absent.getTimeoutAfter()!=5000
                || !Notification.CATEGORY_MISSED_CALL.equals(missed.category) || missed.contentIntent == null
                || missed.getChannelId().equals(ring.getChannelId())) throw new IllegalStateException();
        for (Notification alert : new Notification[]{ring,absent,here,busy,missed}) {
            if (alert.visibility!=Notification.VISIBILITY_PRIVATE || alert.publicVersion==null
                    || "Team".contentEquals(alert.publicVersion.extras.getCharSequence(Notification.EXTRA_TITLE)))
                throw new IllegalStateException();
        }
        android.util.Log.i("OfflineChatCheck","PASS private snapshot and message, ring, missed-call builders");
    }

    private void checkPhotoQuality() throws Exception {
        for (String sample : new String[] {"6", "clear"}) {
            byte[] bytes;
            try (InputStream in = getAssets().open("sharp-" + sample)) {
                bytes = AttachmentInput.read(in, -1);
            }
            boolean transparent = "clear".equals(sample);
            String mime = transparent ? "image/png" : "image/jpeg";
            PhotoRender.Made copy = PhotoRender.standard(bytes, mime);
            if (copy == null || !mime.equals(copy.type) || copy.width != 2048 || copy.height != 1365
                    || copy.bytes.length > AttachmentInput.LIMIT || MediaCleaner.turn(copy.bytes) != 1
                    || !java.util.Arrays.equals(PhotoRender.size(bytes), new int[]{3600, 2400}))
                throw new IllegalStateException();
            MediaCleaner.Cleaned clean = MediaCleaner.clean(copy.bytes);
            if (clean == null || !clean.whole) throw new IllegalStateException();
            android.graphics.Bitmap shown = WebChatTools.sample(clean.bytes, 256);
            if (shown == null || shown.hasAlpha() != transparent
                    || transparent && android.graphics.Color.alpha(shown.getPixel(10, 5)) > 40)
                throw new IllegalStateException();
            shown.recycle();
        }
        android.util.Log.i("OfflineChatCheck", "PASS photo quality, upright JPEG and transparent PNG");
    }

    private void checkGif(int sourceWidth, int expectedWidth, int duration) throws Exception {
        byte[] bytes;
        try (java.io.InputStream in = getAssets().open("test-" + sourceWidth + ".gif")) {
            bytes = AttachmentInput.read(in, -1);
        }
        LegacyGif legacy = LegacyGif.decode(bytes);
        if (legacy == null || legacy.getIntrinsicWidth() != sourceWidth) throw new IllegalStateException();
        android.graphics.Bitmap canvas = android.graphics.Bitmap.createBitmap(
                sourceWidth, sourceWidth / 2, android.graphics.Bitmap.Config.ARGB_8888);
        legacy.setBounds(0, 0, canvas.getWidth(), canvas.getHeight());
        legacy.draw(new android.graphics.Canvas(canvas));
        if (android.graphics.Color.red(canvas.getPixel(10, 10)) < 180) throw new IllegalStateException();
        canvas.recycle();
        GifTranscoder.Result result = GifTranscoder.transcode(getApplicationContext(), bytes);
        if (result.preview.isRecycled() || result.width != expectedWidth || result.height != expectedWidth / 2
                || result.thumbnail.length == 0 || result.mp4.length == 0) throw new IllegalStateException();
        int first = result.preview.getPixel(10, 10);
        if (android.graphics.Color.red(first) < 180 || android.graphics.Color.blue(first) > 70)
            throw new IllegalArgumentException();
        result.preview.recycle();
        android.media.MediaExtractor extractor = new android.media.MediaExtractor();
        int frames = 0;
        try {
            extractor.setDataSource(ChatPlayer.source(result.mp4));
            if (extractor.getTrackCount() != 1) throw new IllegalStateException();
            extractor.selectTrack(0);
            while (extractor.getSampleTime() >= 0) {
                if (Math.abs(extractor.getSampleTime() - GifTranscoder.frameTimeUs(frames)) > 30)
                    throw new IllegalStateException();
                frames++;
                if (!extractor.advance()) break;
            }
            if (frames != GifTranscoder.frameCount(duration)) throw new IllegalStateException();
        } finally { extractor.release(); }
        android.media.MediaMetadataRetriever meta = new android.media.MediaMetadataRetriever();
        try {
            meta.setDataSource(ChatPlayer.source(result.mp4));
            android.graphics.Bitmap thumb = MediaForms.videoPreview(meta, result.width, result.height);
            if (android.os.Build.VERSION.SDK_INT >= 27 && (thumb == null || thumb.getWidth() > 480
                    || thumb.getHeight() > 480 || GifTranscoder.jpeg(thumb).length == 0))
                throw new IllegalStateException();
            if (thumb != null) thumb.recycle();
            long ms = Long.parseLong(meta.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_DURATION));
            android.util.Log.i("OfflineChatCheck", "GIF " + sourceWidth + " to " + result.width
                    + ", duration " + ms + ", frames " + frames);
            android.graphics.Bitmap initial = meta.getFrameAtTime(0, android.media.MediaMetadataRetriever.OPTION_CLOSEST);
            android.graphics.Bitmap last = meta.getFrameAtTime(duration * 1000L - 30000, android.media.MediaMetadataRetriever.OPTION_CLOSEST);
            if (initial == null || last == null) throw new IllegalStateException();
            android.util.Log.i("OfflineChatCheck", "MP4 synthetic top/bottom "
                    + Integer.toHexString(initial.getPixel(10, 10)) + "/" + Integer.toHexString(initial.getPixel(10, initial.getHeight()-5))
                    + " to " + Integer.toHexString(last.getPixel(10, 10)) + "/" + Integer.toHexString(last.getPixel(10, last.getHeight()-5)));
            if (Math.abs(ms - duration) > 2) throw new java.io.IOException();
            if (android.graphics.Color.red(initial.getPixel(10, 10)) < 170 || android.graphics.Color.green(initial.getPixel(10, initial.getHeight()-5)) < 170
                    || last.getWidth() != expectedWidth || android.graphics.Color.blue(last.getPixel(10, 10)) < 170
                    || android.graphics.Color.green(last.getPixel(10, last.getHeight()-5)) < 170)
                throw new IllegalStateException();
            initial.recycle();
            last.recycle();
        } finally { meta.release(); }
    }

    /** Local stand-in for the session's part list. The activity only reads
     * bundled synthetic data, using the production chooser and viewer. */
    private final class SampleFiles implements WebChatTools.MediaSource {
        public long session() { return 1; }
        public long catalog(long s, StickerRecents.Entry item) {
            return "other".equals(item.thread) && item.id.matches("sample-sticker-[0-2]") ? 100 + item.timestampMs : 0;
        }
        public byte[] sticker(long s, StickerRecents.Entry item) {
            if (!item.id.matches("sample-sticker-[0-4]")) return null;
            String suffix = item.id.substring("sample-sticker-".length());
            try (InputStream in = getAssets().open("sticker-" + suffix + ".webp")) {
                return AttachmentInput.read(in, -1);
            } catch (Exception failed) { return null; }
        }
        public long avatarVersion(long s,String thread) {
            // "c:" and an ID is a person: Robin and Jules of the "look" group have a picture, Kim has none.
            return "state-thread".equals(thread) || "c:21".equals(thread) ? 15
                    : "other".equals(thread) || "c:22".equals(thread) ? 16 : 0;
        }
        public byte[] avatar(long s,String thread) {
            long version = avatarVersion(s,thread);
            if (version == 0) return null;
            android.util.Log.i("OfflineChatCheck","Loading bundled profile " + version);
            try (InputStream in = getAssets().open("avatar-" + version + ".png")) {
                return AttachmentInput.read(in, -1);
            } catch (Exception failed) { return null; }
        }
        private boolean album(NativeInbox.Message row) {
            return "other".equals(row.threadId) && "p1".equals(row.id);
        }
        public long stamp(long s, NativeInbox.Message row) { return album(row) ? (1L << 6) | 2L : 0; }
        private boolean sounds(NativeInbox.Message row) { return "sounds".equals(row.threadId); }
        /** The files of the chat "Sounds and motion": tones made here, and two of the bundled moving GIFs. */
        private byte[] soundsFile(NativeInbox.Message row) {
            if (row.kind == NativeInbox.KIND_VOICE) return tone("s2".equals(row.id) ? 12 : 4);
            try (InputStream in = getAssets().open(row.kind == NativeInbox.KIND_IMAGE ? "test-192.gif" : "test-128.gif")) {
                byte[] gif = AttachmentInput.read(in, -1);
                if (row.kind != NativeInbox.KIND_VIDEO) return gif;
                GifTranscoder.Result video = GifTranscoder.transcode(getApplicationContext(), gif);
                video.preview.recycle();
                return video.mp4;
            } catch (Exception failed) { return null; }
        }
        /** The first voice message states its length and bars, the second neither, as a plain chat's. */
        @Override public byte[] voice(long s, NativeInbox.Message row) {
            if (!"s2".equals(row.id) || !sounds(row)) return null;
            byte[] shape = new byte[4 + 48];
            shape[3] = 12;
            for (int i = 4; i < shape.length; i++) shape[i] = (byte)(15 + (i * 37) % 80);
            return shape;
        }
        private boolean shared(NativeInbox.Message row) { return "shared-media".equals(row.threadId) || sharp(row); }
        private boolean sharp(NativeInbox.Message row) { return row.threadId.startsWith("sharp"); }
        /** A picture or the video of the chat "Photo runs". */
        private boolean runs(NativeInbox.Message row) {
            return "photo-runs".equals(row.threadId)
                    && (row.kind == NativeInbox.KIND_IMAGE || row.kind == NativeInbox.KIND_VIDEO);
        }
        /** The bundled picture with the number its ID ends in. */
        private byte[] runPicture(NativeInbox.Message row) {
            try (InputStream in = getAssets().open("run-" + row.id.substring(row.id.lastIndexOf('-') + 1))) {
                return AttachmentInput.read(in, -1);
            } catch (Exception failed) { return null; }
        }
        /** Synthetic bytes for the shared media chat: a bundled picture, a converted GIF as video, or text. */
        private byte[] sharedFile(NativeInbox.Message row) {
            try {
                if (sharp(row) && row.kind == NativeInbox.KIND_IMAGE) {
                    try (InputStream in = getAssets().open(row.id.endsWith("later-photo") ? "sharp-1" : row.id)) {
                        return AttachmentInput.read(in, -1);
                    }
                }
                if (row.kind == NativeInbox.KIND_VIDEO) {
                    try (InputStream in = getAssets().open(sharp(row) || runs(row) ? "sharp-video" : "test-128.gif")) {
                        GifTranscoder.Result video = GifTranscoder.transcode(getApplicationContext(),
                                AttachmentInput.read(in, -1));
                        video.preview.recycle();
                        return video.mp4;
                    }
                }
                if (row.kind != NativeInbox.KIND_IMAGE)
                    return "Synthetic notes".getBytes(java.nio.charset.StandardCharsets.UTF_8);
                try (InputStream in = getAssets().open("avatar-" + (15 + row.id.length() % 2) + ".png")) {
                    return AttachmentInput.read(in, -1);
                }
            } catch (Exception failed) { return null; }
        }
        @Override public long size(long s, NativeInbox.Message row) {
            return shared(row) && row.kind == NativeInbox.KIND_DOCUMENT ? 15 : 0;
        }
        public NativeWebSession.Part[] parts(long s, NativeInbox.Message row) {
            if (shared(row) || sounds(row) || runs(row))
                return new NativeWebSession.Part[]{new NativeWebSession.Part(0, row.kind, null)};
            if (row.kind==NativeInbox.KIND_STICKER) return new NativeWebSession.Part[]{
                    new NativeWebSession.Part(0,NativeInbox.KIND_STICKER,null)};
            if (!album(row)) return null;
            return new NativeWebSession.Part[]{
                    new NativeWebSession.Part(1L, NativeInbox.KIND_IMAGE, "Lake.gif"),
                    new NativeWebSession.Part(2L, NativeInbox.KIND_DOCUMENT, "Map.txt")
            };
        }
        public byte[] preview(long s, NativeInbox.Message row, long token) {
            if (runs(row)) return runPicture(row);
            if (shared(row) || sounds(row)) {
                try (InputStream in = getAssets().open("avatar-" + (15 + row.id.length() % 2) + ".png")) {
                    return AttachmentInput.read(in, -1);
                } catch (Exception failed) { return null; }
            }
            if (row.kind==NativeInbox.KIND_STICKER) return sticker(s,new StickerRecents.Entry(row.threadId,row.id,0));
            if (!album(row) || token != 1) return null;
            try (InputStream in = getAssets().open("test-128.gif")) {
                return AttachmentInput.read(in, -1);
            } catch (Exception failed) { return null; }
        }
        public byte[] load(long s, NativeInbox.Message row, long token) {
            if (sounds(row)) return soundsFile(row);
            if (runs(row)) return row.kind == NativeInbox.KIND_VIDEO ? sharedFile(row) : runPicture(row);
            if (shared(row)) {
                android.util.Log.i("OfflineChatCheck", "Fixture full file opened " + row.kind);
                return sharedFile(row);
            }
            if (row.kind==NativeInbox.KIND_STICKER) return preview(s,row,token);
            if (!album(row)) return null;
            android.util.Log.i("OfflineChatCheck", "Fixture file selected " + token);
            if (token == 2) return "Synthetic map".getBytes(java.nio.charset.StandardCharsets.UTF_8);
            return preview(s, row, token);
        }
        public boolean loop(long s, NativeInbox.Message row) { return sounds(row) && row.kind == NativeInbox.KIND_VIDEO; }
        /** The video of "Photo runs" is the file "large.mp4", when one was put into the app's external folder. */
        @Override public MediaData open(long s, NativeInbox.Message row, long token, MediaTransfer transfer) {
            java.io.File large = new java.io.File(getExternalFilesDir(null), "large.mp4");
            if (!runs(row) || row.kind != NativeInbox.KIND_VIDEO || !large.isFile())
                return MediaData.of(load(s, row, token));
            return transfer.fetch(new SlowCopy(large), MediaFiles.in(getNoBackupFilesDir()), s, row.threadId, row.id, token);
        }
    }

    /** Stands in for the native transfer: copies a local file in pieces, slowly enough to watch and stop. */
    private static final class SlowCopy implements MediaTransfer.Calls {
        private final java.io.File from;
        private volatile long done;
        private volatile boolean stopped;
        private int why;
        SlowCopy(java.io.File from) { this.from = from; }
        @Override public long begin() { return 1; }
        @Override public long[] progress(long transfer) { return new long[] {done, from.length()}; }
        @Override public void cancel(long transfer) { stopped = true; }
        @Override public int end(long transfer) { return why; }
        @Override public Object open(long session, String thread, String message, long token, String directory,
                long room, long transfer) {
            why = from.length() > room ? MediaTransfer.NO_ROOM : 0;
            if (why != 0) return null;
            java.io.File copy = new java.io.File(directory, "sample");
            byte[] piece = new byte[256 * 1024];
            try (InputStream in = new java.io.FileInputStream(from);
                    java.io.OutputStream out = new java.io.FileOutputStream(copy)) {
                for (int read = in.read(piece); read >= 0; read = in.read(piece)) {
                    if (stopped) {
                        why = MediaTransfer.CANCELLED;
                        copy.delete();
                        return null;
                    }
                    out.write(piece, 0, read);
                    done += read;
                    Thread.sleep(20);
                }
                return copy.getPath();
            } catch (Exception failed) {
                why = MediaTransfer.FAILED;
                copy.delete();
                return null;
            }
        }
    }

    /** A rising and falling tone as a WAV file: 8 kHz, one channel, 16 bits. */
    private static byte[] tone(int seconds) {
        int rate = 8000, samples = rate * seconds;
        java.nio.ByteBuffer wav = java.nio.ByteBuffer.allocate(44 + samples * 2).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        wav.put("RIFF".getBytes(java.nio.charset.StandardCharsets.US_ASCII)).putInt(36 + samples * 2)
                .put("WAVEfmt ".getBytes(java.nio.charset.StandardCharsets.US_ASCII)).putInt(16)
                .putShort((short)1).putShort((short)1).putInt(rate).putInt(rate * 2).putShort((short)2).putShort((short)16)
                .put("data".getBytes(java.nio.charset.StandardCharsets.US_ASCII)).putInt(samples * 2);
        for (int i = 0; i < samples; i++) {
            double loud = 0.2 * Math.abs(Math.sin(Math.PI * i / rate));
            double pitch = 330 + 110 * (i / rate % 3);
            wav.putShort((short)(loud * Short.MAX_VALUE * Math.sin(2 * Math.PI * pitch * i / rate)));
        }
        return wav.array();
    }

    /** Whether the made-up person in "Look check" types now: six seconds on, six off. */
    private static boolean someoneTypes() { return android.os.SystemClock.elapsedRealtime() / 6000 % 2 == 0; }

    /** A number is not handed to the dialler: nothing leaves this package. */
    @Override public void startActivity(Intent intent) {
        if (Intent.ACTION_DIAL.equals(intent.getAction())) {
            android.widget.Toast.makeText(this, "Sample: the dialler would open", android.widget.Toast.LENGTH_SHORT).show();
        } else super.startActivity(intent);
    }

    /**
     * The chat "Long" takes texts, replies and files and pretends an answer two seconds later. Nothing leaves the
     * device and no file is changed: a saved message is only added to the pages read here, until the
     * process ends. A text with "refuse" in it is refused, one with "unknown" stays unconfirmed, one with
     * "lost" is confirmed and never saved, and any other is saved. A file counts by its caption, else its name,
     * and is saved as that text.
     */
    private static final class LongSends {
        static final NativeSendFlow.Tracking TRACKING = new NativeSendFlow.Tracking();
        private static final java.util.List<LongSends> taken = new java.util.ArrayList<>();
        private final String target, text;
        private final long due = android.os.SystemClock.elapsedRealtime() + 2000, at = System.currentTimeMillis();
        private boolean saved;

        private LongSends(String target, String text) {
            this.target = target;
            this.text = text;
        }

        static synchronized long take(String target, String text) {
            taken.add(new LongSends(target, text));
            return taken.size();
        }

        private static LongSends of(long request) {
            return request > 0 && request <= taken.size() ? taken.get((int) request - 1) : null;
        }

        private boolean answered() { return android.os.SystemClock.elapsedRealtime() >= due; }

        private boolean kept() {
            return !text.contains("refuse") && !text.contains("unknown") && !text.contains("lost");
        }

        static synchronized NativeSendFlow.Outcome outcome(long request) {
            LongSends send = of(request);
            if (send == null) return null;
            return new NativeSendFlow.Outcome(!send.answered() ? "sending" : send.text.contains("refuse") ? "rejected"
                    : send.text.contains("unknown") ? "unconfirmed" : "confirmed", null, 0);
        }

        static synchronized String savedAs(long request) {
            LongSends send = of(request);
            return send != null && send.answered() && send.kept() ? "pretend-" + request : null;
        }

        /** True when another message is now part of the chat. */
        static synchronized boolean save() {
            boolean added = false;
            for (LongSends send : taken) {
                if (send.saved || !send.answered() || !send.kept()) continue;
                send.saved = added = true;
            }
            return added;
        }

        private static synchronized NativeInbox.Page with(NativeInbox.Page page) {
            java.util.List<NativeInbox.Message> rows = new java.util.ArrayList<>(page.messages);
            for (int i = 0; i < taken.size(); i++) {
                LongSends send = taken.get(i);
                if (!send.saved) continue;
                NativeInboxCompose.Reply reply = null;
                for (NativeInbox.Message row : rows) {
                    if (row.id.equals(send.target)) reply = NativeInboxCompose.Reply.from(row);
                }
                rows.add(0, new NativeInbox.Message("pretend-" + (i + 1), "long", "7", send.text, send.at, null,
                        NativeInbox.Activity.EMPTY, null, false, -1, null, false, NativeInbox.KIND_TEXT, false, false,
                        null, reply));
            }
            return new NativeInbox.Page(rows.toArray(new NativeInbox.Message[0]), page.nextCursor,
                    page.newerCursor, 0);
        }

        /** The same reader, with the saved messages above the newest page of "Long". */
        static NativeInboxController.Reader reader(NativeInboxController.Reader real) {
            return (NativeInboxController.Reader) java.lang.reflect.Proxy.newProxyInstance(
                    ChatFixtureActivity.class.getClassLoader(), new Class<?>[] {NativeInboxController.Reader.class},
                    (self, method, args) -> {
                Object answer;
                try { answer = method.invoke(real, args); }
                catch (java.lang.reflect.InvocationTargetException failed) { throw failed.getCause(); }
                if (!"readHistory".equals(method.getName()) || !"long".equals(args[2]) || args[3] != null) return answer;
                @SuppressWarnings("unchecked")
                java.util.concurrent.Future<NativeInbox.Page> read = (java.util.concurrent.Future<NativeInbox.Page>) answer;
                java.util.concurrent.FutureTask<NativeInbox.Page> added = new java.util.concurrent.FutureTask<>(() -> {
                    NativeInbox.Page page = read.get();
                    return page.isSuccess() ? with(page) : page;
                });
                new Thread(added, "pretend-page").start();
                return added;
            });
        }
    }

    /** Accepts forwards and reports a result a moment later. Nothing is sent. The chat "other" always fails. */
    private static final class Pretend implements NativeSendFlow.Sender {
        private final NativeSendFlow.Sender routes;
        private long request, due;
        private boolean fails;
        Pretend(NativeSendFlow.Sender routes) { this.routes = routes; }
        @Override public boolean allowed() { return true; }
        @Override public boolean online(NativeSendFlow.Kind kind) { return true; }
        @Override public void checkThread(String thread, Consumer<NativeSendFlow.Kind> done) { routes.checkThread(thread, done); }
        @Override public long send(String thread, NativeSendFlow.Kind kind, String text) { return accept(thread); }
        @Override public long large(String thread, NativeSendFlow.Kind kind, String emoji, int size) {
            android.util.Log.i("OfflineChatCheck", "Pretend held reaction, size " + size);
            return accept(thread);
        }
        @Override public long sendFile(String thread, NativeSendFlow.Kind kind, NativeSendFlow.File file) {
            android.util.Log.i("OfflineChatCheck", "Pretend file " + kind + " " + file.mime + " " + file.bytes.length);
            return accept(thread);
        }
        private long accept(String thread) {
            due = android.os.SystemClock.elapsedRealtime() + 1200;
            fails = "other".equals(thread);
            return ++request;
        }
        @Override public NativeSendFlow.Outcome outcome(long id) {
            return android.os.SystemClock.elapsedRealtime() < due ? null
                    : new NativeSendFlow.Outcome(fails ? "not_sent" : "confirmed", "not_connected", 0);
        }
        @Override public boolean live() { return true; }
    }

    /**
     * A microphone that records nothing, since this package has no permission: the button, the time, the hold and
     * what letting go does are the real ones.
     */
    private final class PretendRecording implements Runnable {
        private final android.os.Handler clock = new android.os.Handler(android.os.Looper.getMainLooper());
        private NativeSendBar bar;
        private long since;
        private boolean stopped, playing;

        boolean start(NativeSendBar wanted) {
            bar = wanted;
            stopped = playing = false;
            since = android.os.SystemClock.elapsedRealtime();
            bar.voiceState(true);
            run();
            return true;
        }

        /** Something like speech: words, with a breath between them. */
        private float speech(double seconds) {
            double word = Math.max(0, Math.sin(seconds * 2.1) + .55), syllable = .55 + .45 * Math.sin(seconds * 17) * Math.sin(seconds * 5.3);
            return (float)Math.max(.03, Math.min(1, word * syllable * .75));
        }

        @Override public void run() {
            if (bar == null) return;
            long at = android.os.SystemClock.elapsedRealtime() - since;
            if (!stopped) bar.voiceHeard(speech(at / 1000d), VoiceRecorder.elapsed(at));
            else if (playing) {
                playing = at < 7_000;
                bar.voicePlays(playing, playing ? at / 7000f : 0, VoiceRecorder.elapsed(playing ? at : 7_000));
            }
            clock.postDelayed(this, VoiceRecorder.SAMPLE_MILLIS);
        }

        void stop() {
            stopped = true;
            byte[] heights = new byte[VoiceRecorder.BARS];
            for (int i = 0; i < heights.length; i++) heights[i] = (byte)(100 * speech(i * .11));
            bar.voiceReview(heights, "0:07");
        }

        void play() {
            playing = !playing;
            since = android.os.SystemClock.elapsedRealtime();
            if (!playing) bar.voicePlays(false, 0, "0:07");
        }

        void end() {
            NativeSendBar was = bar;
            bar = null;
            clock.removeCallbacks(this);
            if (was != null) was.voiceState(false);
        }
    }

    /**
     * Archive, unarchive, mark unread and admin changes, answered here a second later: nothing is sent and
     * the saved file is not changed. They follow the sample's "Allow sending" switch, off at first. In the
     * chat "long" no answer comes, "chat-1" is said to have been removed, "chat-2" is refused, and any
     * other is done. Every other change finds no session, as before.
     */
    private final class PretendAccount implements ChatManageFlow.Port {
        private static final long FIRST = 1_000_000;
        private final ChatManageFlow.Port real;
        private final java.util.List<String> threads = new java.util.ArrayList<>();
        private final java.util.List<Long> due = new java.util.ArrayList<>();

        PretendAccount(ChatManageFlow.Port real) { this.real = real; }

        @Override public boolean online() { return true; }
        @Override public boolean sendingAllowed() { return sending; }

        @Override public void request(ChatManageFlow.Command command, java.util.function.LongConsumer done) {
            int action = command.action;
            if (action != ChatManageFlow.ARCHIVE && action != ChatManageFlow.UNARCHIVE
                    && action != ChatManageFlow.MARK_UNREAD && action != ChatManageFlow.MAKE_ADMIN
                    && action != ChatManageFlow.REMOVE_ADMIN && action != ChatManageFlow.APPROVAL_ON
                    && action != ChatManageFlow.APPROVAL_OFF && action != ChatManageFlow.SHARE_CONTACT
                    && action != ChatManageFlow.UNBLOCK_PERSON) {
                real.request(command, done);
                return;
            }
            android.util.Log.i("OfflineChatCheck", "Pretend account change " + action);
            threads.add(command.thread);
            due.add(android.os.SystemClock.elapsedRealtime() + 1200);
            done.accept(FIRST + threads.size() - 1);
        }

        @Override public String state(long request) {
            if (request < FIRST) return real.state(request);
            int at = (int) (request - FIRST);
            if (android.os.SystemClock.elapsedRealtime() < due.get(at)) return "sent";
            String thread = threads.get(at);
            return "long".equals(thread) ? "unknown" : "chat-1".equals(thread) ? "gone"
                    : "chat-2".equals(thread) ? "failed" : "done";
        }

        @Override public void removeSealed(ChatManageFlow.Command command, LongConsumer done) {
            real.removeSealed(command, done);
        }
        @Override public String created(long request) { return real.created(request); }
        @Override public void saved(String thread, Consumer<Boolean> done) { real.saved(thread, done); }
    }

    /** Three made-up accounts. Turning to the third fails once; during the pretend call none can be opened. */
    private static final java.util.List<Accounts.Account> ACCOUNTS = java.util.Arrays.asList(new Accounts.Account(0, "7", "Sample Person"),
            new Accounts.Account(1, "71", "Harbor Bakery"), new Accounts.Account(2, "72", "Robin Hale"));
    private static int openAccount;
    private static boolean failedOnce;
    private static long connectedAt;

    private AccountCarousel.Host pretendAccounts() {
        return new AccountCarousel.Host() {
            @Override public java.util.List<Accounts.Account> all() { return ACCOUNTS; }
            @Override public void picture(TextView view, String account) { }
            @Override public String refusal() { return CallBar.busy() ? AccountCarousel.IN_CALL : null; }
            @Override public void turn(String account, Consumer<String> refused) {
                if ("72".equals(account) && !failedOnce) {
                    failedOnce = true;
                    getWindow().getDecorView().postDelayed(() -> refused.accept("Can't open this account"), 1500);
                    return;
                }
                openAccount = "71".equals(account) ? 1 : "72".equals(account) ? 2 : 0;
                connectedAt = android.os.SystemClock.elapsedRealtime() + 3000;
                recreate();
            }
            @Override public void add() { android.util.Log.i("OfflineChatCheck", "Add an account"); }
            @Override public boolean connecting() { return android.os.SystemClock.elapsedRealtime() < connectedAt; }
        };
    }

    /** The real screen parts with a pretend server search. "lost" fails until it is asked a second time. */
    private NativeInboxView.Features searching(WebChatTools features) {
        PretendRecording microphone = new PretendRecording();
        long[] due = {0, 0, 0};
        String[] asked = {""};
        // Every second pull on the chat list finds no connection, so that both signs can be seen.
        int[] pulls = {0};
        return (NativeInboxView.Features) java.lang.reflect.Proxy.newProxyInstance(
                ChatFixtureActivity.class.getClassLoader(), new Class<?>[] {NativeInboxView.Features.class}, (self, method, args) -> {
            switch (method.getName()) {
                // The sample's database holds no name of its own for the account.
                case "ownName":
                    ((Consumer<String>) args[0]).accept(ACCOUNTS.get(openAccount).name);
                    return null;
                case "ownAccount":
                    return ACCOUNTS.get(openAccount).id;
                case "accounts":
                    return pretendAccounts();
                case "voice":
                    microphone.start((NativeSendBar) args[1]);
                    return null;
                case "voiceHold":
                    return microphone.start((NativeSendBar) args[1]);
                case "voiceStop":
                    microphone.stop();
                    return null;
                case "voicePlay":
                    microphone.play();
                    return null;
                case "voiceSend":
                case "voiceDiscard":
                    microphone.end();
                    return null;
                // Someone types in the "look" group now and then, so that the bubble comes and goes.
                case "typingThreads":
                    return someoneTypes() ? new String[] {"look"} : new String[0];
                case "typing":
                    return someoneTypes() && "look".equals(args[0]) ? new String[] {"Robin"} : null;
                // Two chats whose person is active and one who was, while the switch in Settings is on.
                case "activeNow":
                    return ChatPresence.shown(ChatFixtureActivity.this)
                            && ("sharp".equals(args[0]) || "other".equals(args[0]));
                case "lastActive":
                    return !ChatPresence.shown(ChatFixtureActivity.this) ? ""
                            : "sharp".equals(args[0]) || "other".equals(args[0]) ? Presence.ACTIVE_NOW
                            : "sounds".equals(args[0]) ? Presence.ago(12 * 60_000L) : "";
                case "connected":
                    return pulls[0]++ % 2 == 0;
                case "reconnect": return true;
                case "searchServer":
                    due[1] = asked[0].equals(args[1]) ? 1 : 0;
                    asked[0] = (String) args[1];
                    due[0] = android.os.SystemClock.elapsedRealtime() + 1500;
                    due[2] = 1;
                    android.util.Log.i("OfflineChatCheck", "Server search asked");
                    return 9L;
                case "serverSearchMore":
                    due[0] = android.os.SystemClock.elapsedRealtime() + 1500;
                    due[2] = 2;
                    android.util.Log.i("OfflineChatCheck", "Server search page asked");
                    return true;
                case "removalKind":
                    // So that a held message of the plain group offers Pin, Unpin and Remove for you. The
                    // chat tools have no session here, so a choice says that nothing was sent.
                    if (!"700".equals(args[0])) {
                        try { return method.invoke(features, args); }
                        catch (java.lang.reflect.InvocationTargetException failed) { throw failed.getCause(); }
                    }
                    ((java.util.function.IntConsumer) args[1]).accept(MessageActions.FOR_YOU);
                    return null;
                case "endServerSearch":
                    android.util.Log.i("OfflineChatCheck", "Server search closed");
                    return null;
                case "serverSearchResult":
                    if (android.os.SystemClock.elapsedRealtime() < due[0]) return null;
                    if ("lost".equals(asked[0]) && due[1] == 0) return new String[] {"failed", "0"};
                    java.util.List<String> out = new java.util.ArrayList<>(java.util.Arrays.asList("done", due[2] < 2 ? "1" : "0"));
                    String[][] hits = {{"long-1199", "2199", "", "synthetic line 1199", "1"},
                            {"far-1", "1500", "Ada", "synthetic snippet with " + asked[0] + " from the server", "0"},
                            {"long-3", "1003", "", "synthetic line 3", "1"}, {"far-2", "900", "", "synthetic older " + asked[0], "0"}};
                    for (int i = 0; i < (due[2] < 2 ? 3 : 4); i++) out.addAll(java.util.Arrays.asList(hits[i]));
                    return out.toArray(new String[0]);
                default:
                    break;
            }
            try { return method.invoke(features, args); }
            catch (java.lang.reflect.InvocationTargetException failed) { throw failed.getCause(); }
        });
    }

    private void ready(String path) {
        if (isDestroyed() || isFinishing()) return;
        this.path = path;
        if (gate.locked()) return;
        NativeSendFlow.Sender stub = new NativeSendFlow.Sender() {
            @Override public boolean allowed() { return true; }
            @Override public void checkThread(String thread, Consumer<NativeSendFlow.Kind> done) {
                done.accept("state-thread".equals(thread) || "group".equals(thread) || "look".equals(thread) || "vanishing".equals(thread)
                        || "shared-media".equals(thread) || "sounds".equals(thread) || thread.startsWith("sharp")
                        || "photo-runs".equals(thread) || "702".equals(thread) ? NativeSendFlow.Kind.ENCRYPTED
                        : "asks".equals(thread) ? NativeSendFlow.Kind.REQUEST : "junk".equals(thread) ? NativeSendFlow.Kind.SPAM
                        : NativeSendFlow.Kind.PLAIN);
            }
            @Override public NativeSendFlow.Tracking tracking() { return LongSends.TRACKING; }
            @Override public long send(String thread, NativeSendFlow.Kind kind, String text) {
                return "long".equals(thread) ? LongSends.take(null, text) : 0;
            }
            @Override public long reply(String thread, NativeSendFlow.Kind kind, String target, String text) {
                return "long".equals(thread) ? LongSends.take(target, text) : 0;
            }
            @Override public long large(String thread, NativeSendFlow.Kind kind, String emoji, int size) {
                android.util.Log.i("OfflineChatCheck", "Pretend held reaction, size " + size);
                return LongSends.take(null, emoji);
            }
            @Override public long sendFile(String thread, NativeSendFlow.Kind kind, NativeSendFlow.File file) {
                return "long".equals(thread)
                        ? LongSends.take(null, file.caption.isEmpty() ? file.name : file.caption) : 0;
            }
            @Override public long react(String thread, NativeSendFlow.Kind kind, String target, String emoji) {
                android.util.Log.i("OfflineChatCheck", emoji.isEmpty() ? "Reaction removal asked" : "Reaction asked");
                return 0;
            }
            @Override public String savedAs(long session, long request) { return LongSends.savedAs(request); }
            @Override public NativeSendFlow.Outcome outcome(long request) { return LongSends.outcome(request); }
            @Override public boolean live() { return true; }
        };
        NativeInboxController controller = NativeInboxController.forReader(path, "7",
                LongSends.reader(new NativeWebInbox.Reader(stub)), null);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setFitsSystemWindows(true);
        sampleThemes();
        features = new WebChatTools(this, "7", new SampleFiles(), () -> new Pretend(stub));
        features.sampleAnswers(PretendAccount::new);
        FullScreen.paint(this, root, features.palette());
        features.settings = this::openSettings;
        setContentView(root);
        boolean restored = keptInbox != null && controller.restoreState(keptInbox);
        keptInbox = null;
        if (!restored) controller.start();
        view = new NativeInboxView(this, root, controller, getResources().getDisplayMetrics().density, this::finish, searching(features));
        MessageExpiry.watch(this, path, "7");
        view.setExpiry(MessageExpiry.VIEW);
        if (restored) NativeInbox.Changes.publish(path, "7");
        String asked = getIntent().getStringExtra(WebSessionStatusActivity.EXTRA_THREAD);
        if (!restored && asked != null) view.openAtNewest(asked);
        watchPretendSends(path);
        String details = keptDetails;
        keptDetails = null;
        if (details != null && restored) view.openDetails(details);
        PhotoDraft photo = keptPhoto;
        keptPhoto = null;
        if (photo != null) {
            if (restored) features.restorePhoto(photo);
            else photo.release();
        }
        ViewerKept viewer = kept;
        kept = null;
        if (viewer != null) {
            if (resumed) features.restoreViewer(viewer);
            else viewer.release();
        }
        if (keptSettings) openSettings();
        keptSettings = false;
        // Stands in for ShareActivity, which needs a live session.
        java.util.List<android.net.Uri> files = ShareActivity.files(getIntent());
        CharSequence words = getIntent().getCharSequenceExtra(android.content.Intent.EXTRA_TEXT);
        if (files != null && (!files.isEmpty() || words != null)) {
            String refused = features.share(words, files, getIntent().getType(),
                    left -> android.util.Log.i("OfflineChatCheck", "Share list " + (left == null ? "closed" : "refused the file")),
                    () -> android.util.Log.i("OfflineChatCheck", "Share released"));
            android.util.Log.i("OfflineChatCheck", refused == null ? "Share offered" : "Share refused");
        }
    }

    /**
     * Three made-up themes for the color picker: bubbles alone, gradients everywhere, and a picture. The
     * picture's address is one that is always refused, so only the kept file is ever shown.
     */
    private void sampleThemes() {
        java.io.File list = new java.io.File(getNoBackupFilesDir(), "theme-list-7.tsv");
        java.io.File art = new java.io.File(getCacheDir(), "theme-art-7");
        String address = "https://sample.invalid/rings.png";
        int violet = 0xff7b2ff7, rose = 0xfff107a3, sea = 0xff0b6e4f, sky = 0xff1b4b91;
        String pale = 0xffe8f6ef + "," + 0xffcfe3ff, deep = 0xff06281d + "," + 0xff0a1c3a;
        String own = violet + "," + rose + "," + 0xffb3261e, two = sea + "," + sky;
        String[] lines = {
                "901\tSample dusk\t" + violet + "\t" + own + "\t\t\t\t" + violet + "\t" + own + "\t\t\t",
                "902\tSample shore\t" + sea + "\t" + two + "\t" + 0xffffffff + "," + 0xffd7efe4 + "\t" + pale + "\t\t"
                        + 0xff3fbf95 + "\t" + two + "\t" + 0xff1d3a30 + "," + 0xff1c2b49 + "\t" + deep + "\t",
                "903\tSample rings\t" + rose + "\t" + own + "\t\t" + pale + "\t" + address + "\t"
                        + rose + "\t" + own + "\t\t" + deep + "\t" + address};
        try {
            if (!list.exists()) Files.write(list.toPath(), java.util.Arrays.asList(lines));
            java.io.File kept = new java.io.File(art, ThemeArt.name(address));
            if (kept.exists() || !art.isDirectory() && !art.mkdirs()) return;
            android.graphics.Bitmap rings = android.graphics.Bitmap.createBitmap(540, 1200,
                    android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Canvas canvas = new android.graphics.Canvas(rings);
            canvas.drawColor(sky);
            android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
            for (int i = 12; i > 0; i--) {
                paint.setColor(i % 3 == 0 ? rose : i % 3 == 1 ? 0xffffd166 : sea);
                canvas.drawCircle(270, 500, i * 48, paint);
            }
            try (java.io.OutputStream out = new java.io.FileOutputStream(kept)) {
                rings.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, out);
            }
            rings.recycle();
        } catch (java.io.IOException full) {
            android.util.Log.i("OfflineChatCheck", "No sample themes");
        }
    }

    /** Stands in for the service's status poll while a pretend send is under way. */
    private void watchPretendSends(String path) {
        android.os.Handler main = new android.os.Handler(android.os.Looper.getMainLooper());
        main.post(new Runnable() {
            @Override public void run() {
                if (isDestroyed() || isFinishing() || view == null) return;
                if (LongSends.save()) NativeInbox.Changes.publish(path, "7");
                view.refreshSend();
                main.postDelayed(this, 500);
            }
        });
    }

    private void openSettings() {
        if (settings != null || isFinishing() || isDestroyed()) return;
        settings = new SettingsScreen(this, features.palette(), new SampleSettings(), () -> settings = null);
        settings.show();
    }

    /** Stands in for the signed-in screen. Everything here is made up and stays in this process, except
     * the Dark mode choice, which this package saves as the app does. */
    private final class SampleSettings implements SettingsScreen.Host {
        @Override public SettingsRows.Facts facts() {
            SettingsRows.Facts facts = new SettingsRows.Facts();
            facts.connection = SettingsRows.Connection.LIVE;
            facts.bubbles = Bubbles.supported(ChatFixtureActivity.this);
            facts.bubblesChosen = Bubbles.chosen(ChatFixtureActivity.this);
            facts.bubblesAllowed = Bubbles.allowed(ChatFixtureActivity.this);
            facts.lists = facts.switches = facts.notifications = true;
            facts.sending = sending;
            facts.sharing = sharing;
            facts.previews = previews;
            facts.dataSaver = DataSaver.chosen(ChatFixtureActivity.this);
            facts.canSavePhotos = SavePhotos.supported();
            facts.savePhotos = SavePhotos.on(ChatFixtureActivity.this);
            facts.emoticons = Emoticons.on(ChatFixtureActivity.this);
            facts.androidSaver = DataSaver.androidSaver(ChatFixtureActivity.this);
            facts.account = true;
            facts.appLock = LockGate.on(ChatFixtureActivity.this);
            facts.screenLock = LockGate.screenLock(ChatFixtureActivity.this);
            facts.lockAfter = AppLock.label(LockGate.after(ChatFixtureActivity.this));
            facts.dark = DarkMode.choice(DarkMode.of(ChatFixtureActivity.this));
            return facts;
        }
        @Override public String account() { return "7"; }
        @Override public void name(Consumer<String> done) { done.accept("Sample Person"); }
        @Override public void avatar(TextView picture) { features.ownAvatar(picture); }
        @Override public void press(SettingsRows.Id id) {
            if (id == SettingsRows.Id.BLOCKED) {
                features.showBlocked();
            } else if (id == SettingsRows.Id.RESTRICTED) {
                features.showRestricted(thread -> { settings.dismiss(); view.openAtNewest(thread); });
            } else if (id == SettingsRows.Id.OWN_LINK) {
                features.showOwnLink();
            } else if (id == SettingsRows.Id.LOG_OUT) {
                LogOutQuestion.show(ChatFixtureActivity.this,
                        () -> android.util.Log.i("OfflineChatCheck", "Log out confirmed. Nothing is removed here."));
            } else android.util.Log.i("OfflineChatCheck", "Settings row pressed: " + id);
        }
        @Override public void set(SettingsRows.Id id, boolean on) {
            if (id == SettingsRows.Id.SENDING) sending = on;
            else if (id == SettingsRows.Id.ACTIVITY) sharing = on;
            else if (id == SettingsRows.Id.PREVIEWS) previews = on;
            else if (id == SettingsRows.Id.BUBBLES) {
                Bubbles.choose(ChatFixtureActivity.this, on);
                if (!on) MessageNotifier.closeBubbles(ChatFixtureActivity.this, "7");
                else if (!Bubbles.allowed(ChatFixtureActivity.this)) Bubbles.settings(ChatFixtureActivity.this);
            }
            else if (id == SettingsRows.Id.DATA_SAVER) DataSaver.choose(ChatFixtureActivity.this, on);
            else if (id == SettingsRows.Id.SAVE_PHOTOS) SavePhotos.choose(ChatFixtureActivity.this, on);
            else if (id == SettingsRows.Id.EMOTICONS) Emoticons.choose(ChatFixtureActivity.this, on);
            else if (id == SettingsRows.Id.APP_LOCK && LockGate.screenLock(ChatFixtureActivity.this))
                LockGate.confirm(ChatFixtureActivity.this, on ? "Turn on app lock" : "Turn off app lock", () -> {
                    LockGate.save(ChatFixtureActivity.this, on);
                    AppLock.PROCESS.unlocked();
                    gate.secure();
                    if (on) previews = false;
                    if (settings != null) settings.refresh();
                });
        }
        @Override public void lockAfter(long delay) { LockGate.saveDelay(ChatFixtureActivity.this, delay); }
        @Override public void dark(DarkMode.Choice choice) { DarkMode.apply(ChatFixtureActivity.this, choice); }
    }

    /** For the attachment picker, which needs no permission. */
    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (gate.result(request, result)) return;
        if (features != null) features.result(request, result, data);
    }

    /** For the recent photos of the attach sheet, which reads the emulator's own gallery. */
    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == RecentMedia.REQUEST && features != null) features.galleryPermissionResult(results);
        if (request == LocationPrompt.REQUEST && features != null) features.locationPermissionResult(results);
    }

    @Override public void onBackPressed() { if (view != null) view.back(); else finish(); }
    /** As the signed-in screen does. */
    @Override public Object onRetainNonConfigurationInstance() {
        ViewerKept open = features == null ? null : features.keepViewer();
        PhotoDraft editing = features == null ? null : features.keepPhoto();
        Turned turned = new Turned(open == null ? kept : open, view == null ? keptInbox : view.saveState(),
                features == null ? keptDetails : features.detailsThread(), settings != null || keptSettings,
                sending, sharing, previews);
        turned.photo = editing == null ? keptPhoto : editing;
        return turned;
    }
    @SuppressWarnings("deprecation")
    @Override public void startActivityForResult(Intent intent, int request, Bundle options) {
        super.startActivityForResult(intent, request, options);
        gate.errand();
    }
    @Override protected void onStart() { super.onStart(); gate.start(); }
    @Override protected void onStop() { gate.stop(); super.onStop(); }
    @Override protected void onResume() { super.onResume();
        if (features != null) features.resumed();
        if (settings != null) settings.refresh(); resumed = true; gate.resume(); MessageExpiry.resumed(); if (view != null) view.refreshTimes(); }
    @Override protected void onPause() {
        if (view != null) view.pauseTyping();
        if (features != null) features.pause();
        resumed = false;
        super.onPause();
    }
    @Override protected void onDestroy() {
        unregisterReceiver(changed);
        gate.destroy();
        if (settings != null) settings.dismiss();
        if (view != null) view.dispose();
        super.onDestroy();
    }
}
