package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.*;
import android.graphics.drawable.*;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.widget.*;
import java.io.*;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.*;
import java.util.function.Consumer;

/** Account-scoped UI for one inbox. No storage permission or persistent plaintext media cache. */
final class WebChatTools implements NativeInboxView.Features {
    private static final int PICK = 71, EXPORT = 72, CAPTURE = 73, PICK_STORY = 79, PICK_THEME = 80;
    /** The runtime-permission request code for the voice-note microphone. The activity forwards its result here. */
    public static final int VOICE_REQUEST = 74, CAMERA_REQUEST = 75;
    private static final int[] COLORS = {0xff0060df, 0xff7436c9, 0xffb62061, 0xff006c58, 0xffb3410a, 0xff343a48};
    private static final String[] THEMES = {"Ocean blue", "Violet", "Berry", "Pine", "Sunset", "Graphite"};

    private final Activity activity;
    private final String account;
    private final SharedPreferences themes, shortcuts;
    /** The server's themes, on top of the colours kept in {@link #themes}. */
    private final ThemeScreen looks;
    private ThemeSheet themeSheet;
    private ThemePreview themePreview;
    /** The chat a photo is being picked for, and what runs once it lies behind it. */
    private String themeThread;
    private Runnable themeChanged;
    /** What the system bars wear while nothing is held, and whether something is. */
    private int statusColor, footColor;
    /** The icons over the header are white or dark as its title is. */
    private boolean statusWhite;
    private boolean dimmed;
    private android.animation.ValueAnimator statusFade;
    /** Draws the open chat's look again. */
    Runnable appearance;
    private final ChatAlerts alerts;
    private final Palette palette;
    private final ExecutorService files = Executors.newSingleThreadExecutor();
    /** Copies of large picked files, so that small ones never wait behind one. */
    private final ExecutorService copies = Executors.newSingleThreadExecutor();
    /** The copies that run or wait, each with the box that says how far it is. Main thread only. */
    private final java.util.Map<LargeAttachment.Watch, AlertDialog> preparing = new java.util.HashMap<>();
    private final ChatMedia media;
    private final AwayMemory away;
    private final NativeChatDrafts drafts;
    private volatile boolean disposed;
    private AlertDialog dialog;
    private AlertDialog playback;
    /** The view-once photo or video on screen. Leaving closes it. */
    private android.app.Dialog viewingOnce;
    private final StoryFeed stories;
    /** The chat list draws its row again. */
    Runnable storiesChanged = () -> {};
    /** The progress of a large file on its way out. */
    /** The list of an edited message's earlier texts, the message it is of and what it shows. */
    private AlertDialog history;
    private NativeInbox.Message historyRow;
    private String historyText;
    /** The attachment sheet, while it is up. */
    private Dialog sheet;
    private RecentMedia recent;
    /** The list of who reacted, while it is up, and the way its own row removes a reaction. */
    private Dialog reactions;
    private java.util.function.Function<NativeInbox.Message, java.util.function.BooleanSupplier> unreact;
    private java.util.function.Function<NativeInbox.Message, ViewerAnswer> answers;
    private PinnedMessagesScreen pinned;
    private CompareKeysScreen keys;
    private android.app.Dialog composer;
    /** Opens a chat on the screen underneath, such as a group just created. */
    private java.util.function.Consumer<String> openChat;
    private final ChatManager manager;
    private final PollActions polls;
    private volatile long mediaGeneration;
    private final MediaSource source;
    private final VoiceRows sounding;
    private final MediaFacts facts;
    private final Runnable voiceRemoved;
    /** Two, so that a second message does not wait behind the download of the first. */
    private final ThreadPoolExecutor sounds = new ThreadPoolExecutor(2, 2, 10, TimeUnit.SECONDS,
            new LinkedBlockingQueue<>());
    private NativeSendBar target;
    private String targetThread;
    private boolean asSticker;
    /** The pick that is out went to Android's photo picker. */
    private boolean fromPhotos;
    private long targetGeneration, pendingVoiceGeneration, voiceGeneration;
    private MediaData exporting;
    /** Watches the message of the file that waits for a place to be saved, and says whether it went. */
    private MessageGone exportWatch;
    private java.util.concurrent.atomic.AtomicBoolean exportRemoved;
    /** For the copy another app is reading, which outlives any screen. */
    private static MessageGone shareWatch, copyWatch;
    private static final ExecutorService LOOKS = Executors.newSingleThreadExecutor();
    /** Downloads of attachments, apart from the file worker so that nothing waits behind one. */
    private final ExecutorService bulk = Executors.newSingleThreadExecutor();
    /** The one the "Opening attachment" dialog waits for. */
    private MediaTransfer opening;
    private final StickerRecents favorites;
    private StickerTray tray;
    /** The packs in the panel. */
    private StickerShelf shelf;
    private Dialog mediaSearch;
    private final DataSaver stickerSaver;
    private final ChatPresence presence;
    /** "Location" in an encrypted chat: nothing of a position is read before that choice. */
    private final LocationPrompt location;
    // Camera capture: the one cache file the camera app writes to, remembered until its result lands.
    private Uri pendingCapture;
    // Voice note: at most one recording at a time, owned by this inbox, deleted after send or discard.
    private VoiceRecorder recorder;
    private NativeSendBar voiceBar;
    private String voiceThread;
    /** What was recorded and is not sent yet, and its player once it was asked for. */
    private Recorded recorded;
    private android.media.MediaPlayer listening;
    private final Runnable listener = new Runnable() {
        @Override public void run() {
            if (listening == null || recorded == null || voiceBar == null) return;
            int at = listening.getCurrentPosition();
            voiceBar.voicePlays(true, at / (float)Math.max(1, recorded.millis), VoiceRecorder.elapsed(at));
            voiceTick.postDelayed(this, 50);
        }
    };

    private static final class Recorded {
        final File file;
        final long millis;
        final byte[] shape;
        /** On its way: a second press does nothing. */
        boolean leaving;
        Recorded(File file, long millis, byte[] shape) {
            this.file = file;
            this.millis = millis;
            this.shape = shape;
        }
    }
    private NativeSendBar pendingVoiceBar;
    /** What goes on once the camera is allowed. */
    private Runnable cameraAllowed;
    private String pendingVoiceThread;
    /** Held while a held recording runs, so that a ringing phone ends it. */
    private AudioFocusRequest focus;
    private final Handler voiceTick = new Handler(Looper.getMainLooper());
    private final Runnable voiceTicker = new Runnable() {
        @Override public void run() {
            if (recorder == null) return;
            long elapsed = recorder.elapsed();
            recorder.sample();
            if (voiceBar != null) voiceBar.voiceHeard(recorder.level(), VoiceRecorder.elapsed(elapsed));
            if (elapsed >= VoiceRecorder.MAX_MILLIS) {
                voiceStop();
                note("Recording time limit reached.");
                return;
            }
            voiceTick.postDelayed(this, VoiceRecorder.SAMPLE_MILLIS);
        }
    };

    /** Makes a sender of its own for each forward, so the composer never sees those requests. */
    private final java.util.function.Supplier<NativeSendFlow.Sender> senders;
    private ForwardSheet forwarding;
    private NativeInbox.Message shareFirst;
    private java.util.function.Consumer<String> shareProgress;

    /** The files of one confirm that are on their way, or null, and what looks for news of them. */

    /** Videos that are converted before they are sent. */
    private final VideoSends videos;
    /** Whether the picker that is up was asked for photos and videos, rather than for files. */
    private boolean targetMedia;

    private SharedMediaScreen sharedMedia;
    private PhotoSetPage photoSet;
    /** A viewer kept over a turn of the phone, waiting for the details screen that was under it. */
    private ViewerKept waitingViewer;
    /** The list the media screen's chosen photo came from, until the viewer takes it. */
    private java.util.List<NativeInbox.Message> viewerAround;
    private ChatDetailsScreen details;
    private final PersonScreen person;
    private final PhotoSaver saver;
    private final StreetAddresses streets;
    /** The chat whose details are open or being read, or null. */
    private String detailsThread;
    private MediaViewer viewer;
    /** The photo being edited, or confirmed after it was, and the editor while it is up. */
    private PhotoDraft photo;
    /** The picked file that is about. */
    private MediaSends.Item photoItem;
    /** What was picked, above the message box, and one of it over the whole screen. */
    private HeldRow heldRow;
    private SendPreview preview;
    private PhotoEditor editor;
    private AlertDialog photoQuestion;
    /** The composer of the chats on this screen, which an edited photo goes back to. */
    private NativeSendBar composerBar;
    /** The longest side of the picture the editor shows. */
    private static final int EDIT_EDGE = 1600;
    /** The chat screen this belongs to, so that only one in use marks a chat read. Null draws no chat. */
    MessengerSyncState.Screen screen;
    /** Opens Settings; null where there is none, as on the share screen. */
    Runnable settings;
    private java.util.function.Consumer<NativeInbox.Message> showInChat;

    WebChatTools(Activity activity, String account, java.util.function.Supplier<NativeSendFlow.Sender> senders) {
        this(activity, account, null, senders);
    }

    WebChatTools(Activity activity, String account, MediaSource mediaSource,
            java.util.function.Supplier<NativeSendFlow.Sender> senders) {
        this.senders = senders;
        source = mediaSource == null ? new SessionMedia() : mediaSource;
        this.activity = activity;
        this.account = account;
        alerts = new ChatAlerts(activity, account);
        themes = activity.getSharedPreferences("chat-colors-" + account, Context.MODE_PRIVATE);
        shortcuts = activity.getSharedPreferences("quick-emoji-" + account, Context.MODE_PRIVATE);
        palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
        String stickerFile = StickerRecents.preferencesName(account);
        final SharedPreferences stickerPrefs = stickerFile == null ? null : activity.getSharedPreferences(stickerFile, Context.MODE_PRIVATE);
        favorites = new StickerRecents(new StickerRecents.Store() {
            public String read() { return stickerPrefs == null ? null : stickerPrefs.getString("favorites", null); }
            public void write(String value) { if (stickerPrefs != null) stickerPrefs.edit().putString("favorites", value).apply(); }
        });
        facts = new MediaFacts(new MediaFacts.Files() {
            @Override public long session() { return source.session(); }
            @Override public String name(long session, NativeInbox.Message row) {
                NativeWebSession.Part[] parts = source.parts(session, row);
                if (parts == null || parts.length != 1) return null;
                return parts[0].token == 0 ? row.body : parts[0].filename;
            }
            @Override public long size(long session, NativeInbox.Message row) { return source.size(session, row); }
            @Override public int seconds(long session, NativeInbox.Message row) { return source.seconds(session, row); }
        }, sounds, activity::runOnUiThread);
        media = new ChatMedia(activity, account, source, facts);
        away = new AwayMemory(activity, media::away, media::chatClosed);
        videos = new VideoSends(activity, this);
        stickerSaver = new DataSaver(activity);
        presence = new ChatPresence(activity);
        stories = new StoryFeed(activity, account, palette, new StoryFeed.Host() {
            @Override public long handle() { return WebChatTools.this.handle(); }
            @Override public boolean ready() {
                return screen != null && MessengerSyncState.watching(screen) && MessengerSyncState.get().live();
            }
            @Override public boolean sparing() { return stickerSaver.sparing(); }
            @Override public void face(TextView view, String person) { media.avatar(view, person); }
            @Override public void faces(java.util.Set<String> people) { media.named(people); }
            @Override public String chat(String person) {
                try { return NativePeople.findChatNative(inboxPath(), WebChatTools.this.account, person); }
                catch (RuntimeException | LinkageError failed) { return null; }
            }
            @Override public void find(String name, java.util.function.Consumer<String> open) { compose(name, open); }
            @Override public void changed() { if (!disposed) storiesChanged.run(); }
            @Override public void note(String text) { WebChatTools.this.note(text); }
            @Override public boolean sending() { return manager.sendingAllowed(); }
            @Override public void pick() { pickStory(); }
        });
        media.strangers(stories::face);
        location = new LocationPrompt(activity, this::chatHeading, this::note);
        statusColor = footColor = palette.background;
        statusWhite = palette.dark;
        looks = new ThemeScreen(activity, account, palette, themes, this::handle, this::plainColor);
        looks.changed = () -> { if (!disposed && appearance != null) appearance.run(); };
        sounds.allowCoreThreadTimeOut(true);
        VoiceOutput output = new VoiceOutput(activity);
        sounding = new VoiceRows(new VoiceRows.Files() {
            @Override public long session() { return source.session(); }
            @Override public Long token(long session, NativeInbox.Message row) {
                NativeWebSession.Part[] parts = source.parts(session, row);
                return parts != null && parts.length == 1 ? parts[0].token : null;
            }
            @Override public MediaData load(long session, NativeInbox.Message row, long token,
                    MediaTransfer transfer) {
                return source.open(session, row, token, transfer);
            }
            @Override public byte[] shape(long session, NativeInbox.Message row) { return source.voice(session, row); }
        }, output, sounds, activity::runOnUiThread, () -> note("Reconnect to open this attachment"));
        voiceRemoved = sounding::forgetRemoved;
        MessageExpiry.onRemoved(voiceRemoved);
        drafts = new NativeChatDrafts(activity, account);
        manager = new ChatManager(activity, account, palette, media::avatar, media::savedAvatar);
        streets = StreetAddresses.create(activity, activity::runOnUiThread);
        saver = SavePhotos.saver(activity, account, activity::runOnUiThread);
        person = new PersonScreen(activity, palette, new PersonHost());
        manager.people(this::openPerson);
        polls = new PollActions(activity, account, palette);
    }

    long handle() {
        MessengerSyncState.Snapshot s = MessengerSyncState.get();
        return !disposed && !MessengerSyncState.signingOut && account.equals(s.account) ? s.handle : 0;
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }
    void note(String text) { if (!disposed) Toast.makeText(activity,text,Toast.LENGTH_SHORT).show(); }
    private void show(AlertDialog next) {
        if (dialog != null) dialog.dismiss();
        if (disposed || activity.isFinishing() || activity.isDestroyed()) return;
        dialog = next;
        next.show();
    }

    void locationPermissionResult(int[] results) { if (!disposed) location.permissionResult(results); }

    void pause() {
        location.paused();
        ++mediaGeneration;
        presence.pause(handle());
        stories.pause();
        sounding.pause();
        media.rest();
        if (playback != null) playback.dismiss();
        if (viewingOnce != null) viewingOnce.dismiss();
        closeReactions();
        closeHistory();
        if (viewer != null) viewer.pause();
        // The mic must not stay hot while the screen is away. What was said until then is kept, to be heard and sent.
        voiceStop();
        stopListening();
    }

    @Override public void dispose() {
        disposed = true;
        stories.dispose();
        // App lock and a closed screen end it: the listener goes and nothing is sent.
        location.end();
        person.dismiss();
        if (dialog != null) dialog.dismiss();
        if (viewingOnce != null) viewingOnce.dismiss();
        closeSheet();
        closeReactions();
        closeHistory();
        if (composer != null) composer.dismiss();
        if (forwarding != null) forwarding.close();
        if (sharedMedia != null) sharedMedia.dismiss();
        if (photoSet != null) photoSet.dismiss();
        closeDetails();
        if (viewer != null) viewer.close();
        if (waitingViewer != null) waitingViewer.release();
        waitingViewer = null;
        leavePhoto();
        if (MessengerSyncState.signingOut) MediaSends.forget();
        composerBar = null;
        manager.dispose();
        if (themePreview != null) themePreview.dismiss();
        if (themeSheet != null) themeSheet.dismiss();
        looks.dispose();
        if (statusFade != null) statusFade.cancel();
        polls.dispose();
        closeStickers();
        closeMediaSearch();
        discardVoiceNote();
        MessageExpiry.offRemoved(voiceRemoved);
        sounding.close();
        facts.close();
        sounds.shutdown();
        away.dispose();
        media.dispose();
        drafts.dispose();
        for (java.util.Map.Entry<LargeAttachment.Watch, AlertDialog> one : new ArrayList<>(preparing.entrySet())) {
            one.getKey().cancel();
            if (one.getValue() != null) one.getValue().dismiss();
        }
        preparing.clear();
        // Let queued cleanup blocks run. They discard private files even on a closed screen.
        files.shutdown();
        copies.shutdown();
        videos.dispose();
        if (opening != null) opening.cancel();
        bulk.shutdown();
        forgetExport();
        if (exporting != null) exporting.release();
        exporting = null;
        target = null;
        if (pendingCapture != null) finishCapture(pendingCapture);
        pendingCapture = null;
        pendingVoiceBar = null;
        pendingVoiceThread = null;
    }

    @Override public Palette palette() { return palette; }

    @Override public void composer(NativeSendBar bar) {
        composerBar = bar;
        heldRow = new HeldRow(activity, palette, holding);
        bar.carry(heldRow);
    }

    @Override public boolean canCompose() { return true; }

    @Override public void compose(java.util.function.Consumer<String> open) { compose("", open); }

    @Override public void compose(String name, java.util.function.Consumer<String> open) { compose(name, null, open); }

    private void compose(String name, String id, java.util.function.Consumer<String> open) {
        if (disposed || activity.isFinishing() || activity.isDestroyed() || MessengerSyncState.signingOut
                || composer != null && composer.isShowing()) return;
        java.util.function.Consumer<String> opened = thread -> { if (!disposed) open.accept(thread); };
        composer = NewMessage.show(activity, account, name, id, opened, () -> manager.newGroup(opened), media::savedAvatar);
    }

    void closeCompose() {
        if (composer != null) composer.dismiss();
        composer = null;
    }

    @Override public boolean hasSettings() { return settings != null; }

    @Override public boolean reminders() {
        return !disposed && !MessengerSyncState.signingOut && account.equals(MessengerSyncState.get().account);
    }

    @Override public void remind(NativeInbox.Message row) {
        if (reminders()) new ReminderPicker(activity, this::show, account, row).open();
    }

    /** Set by the screen that can show "Restore chat history". */
    Runnable restore;

    @Override public Runnable restoring() {
        long session = handle();
        return restore != null && session != 0
                && RestoreHistory.offers(RestoreHistory.read(NativeRestore.stateNative(session))) ? restore : null;
    }

    @Override public void openSettings() {
        if (settings != null && !disposed && !MessengerSyncState.signingOut) settings.run();
    }

    /** Settings' Blocked and Your QR code rows. */
    void showBlocked() { if (!disposed) manager.showBlocked(); }

    void showRestricted(java.util.function.Consumer<String> open) { if (!disposed) manager.showRestricted(open); }
    void showOwnLink() { if (!disposed) manager.showOwnLink(); }

    /** The account's own picture. Nothing else asks for it under the account's ID, so it is fetched when it is not held. */
    @Override public void ownAvatar(TextView view) { media.avatar(view, NativeInboxAdapter.PERSON + account); }

    @Override public String ownAccount() { return account; }

    /** Set by the screen that can open another account. A bubble cannot. */
    AccountCarousel.Host accounts;

    @Override public AccountCarousel.Host accounts() { return accounts; }

    /** The picture of an account of this phone. Of one that is not open it is the one kept from when it last was. */
    void accountPicture(TextView view, String id) {
        if (id.equals(account)) { ownAvatar(view); return; }
        files.execute(() -> {
            android.graphics.Bitmap picture = null;
            try {
                AvatarDisk.Entry kept = new AvatarDisk(activity.getCacheDir(), id).last(NativeInboxAdapter.PERSON + id);
                if (kept != null) {
                    picture = sample(kept.jpeg, ChatMedia.AVATAR_EDGE);
                    java.util.Arrays.fill(kept.jpeg, (byte)0);
                }
            } catch (RuntimeException | OutOfMemoryError unreadable) { /* The initial stays. */ }
            android.graphics.Bitmap found = picture;
            if (found != null) activity.runOnUiThread(() -> {
                if (disposed) return;
                view.setBackground(new android.graphics.drawable.BitmapDrawable(activity.getResources(), found));
                view.setText("");
            });
        });
    }

    @Override public void ownName(java.util.function.Consumer<String> done) {
        if (disposed) return;
        String inbox = inboxFile();
        files.execute(() -> {
            String saved = null;
            try { saved = NativePeople.ownNameNative(inbox, account); }
            catch (RuntimeException | LinkageError unreadable) { /* No name is shown. */ }
            String name = SettingsRows.accountName(saved, account);
            Accounts.named(activity.getNoBackupFilesDir(), account, name);
            activity.runOnUiThread(() -> { if (!disposed) done.accept(name); });
        });
    }

    @Override public void requestsWaiting(java.util.function.IntConsumer done) {
        if (disposed) return;
        java.util.concurrent.Future<NativeInbox.Page> read = NativeInbox.readThreadList(inboxFile(), account,
                NativeInboxController.ThreadList.REQUESTS.code, null, 10);
        files.execute(() -> {
            try {
                NativeInbox.Page page = read.get();
                // A read that failed leaves the number as it was.
                if (page == null || !page.isSuccess()) return;
                int waiting = page.messages.size();
                activity.runOnUiThread(() -> { if (!disposed) done.accept(waiting); });
            } catch (InterruptedException stopped) {
                Thread.currentThread().interrupt();
            } catch (java.util.concurrent.ExecutionException unread) { /* As above. */ }
        });
    }

    private String inboxFile() {
        return new java.io.File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getAbsolutePath();
    }

    @Override public android.graphics.drawable.Drawable tabIcon(TabRules.Tab tab, int color) {
        return ChatHeaderIcon.drawable(tab == TabRules.Tab.CHATS ? ChatHeaderIcon.Icon.CHATS
                : ChatHeaderIcon.Icon.MENU, color);
    }

    @Override public android.graphics.drawable.Drawable menuIcon(SettingsRows.Row row) {
        return SettingsScreen.icon(palette, row);
    }

    @Override public boolean removed(String thread) { return manager.deleted(thread); }

    @Override public ChatDrafts drafts() { return drafts; }

    @Override public ThemeLook look(String thread) { return looks.look(thread); }

    @Override public Drawable backdrop(String thread) { return looks.backdrop(thread); }

    /**
     * The color for this chat's outgoing bubbles. Implementation choice, in this order: the color picked on
     * this device, then the theme picked on this device or by the chat's participants, then the color the
     * participants chose (read only, from the server), then the palette default. The server color is never
     * written back.
     */
    @Override public int accent(String thread) {
        if (thread == null) return palette.outgoing;
        ThemeLook look = looks.look(thread);
        return look != null ? look.accent : plainColor(thread);
    }

    /** The same where no theme is worn. */
    private int plainColor(String thread) {
        if (themes.contains(thread)) return themes.getInt(thread, palette.outgoing);
        long handle = handle();
        int server = handle == 0 ? 0 : serverColor(handle, thread);
        return server != 0 ? server : palette.outgoing;
    }

    private static int serverColor(long handle, String thread) {
        try { return NativeWebSession.themeNative(handle, thread); }
        catch (UnsatisfiedLinkError | RuntimeException unavailable) { return 0; }
    }

    @Override public boolean emoticons() { return Emoticons.on(activity); }

    @Override public CharSequence links(String text) { return ChatLinks.mark(text); }

    @Override public void addresses(TextView message) {
        if (streets == null) return;
        String text = message.getText().toString();
        streets.find(text, ranges -> {
            // The row may show another message by now.
            if (disposed || !text.equals(message.getText().toString())) return;
            CharSequence marked = ChatLinks.withAddresses(message.getText(), ranges);
            // The same characters with an underline: the row keeps its size.
            if (marked != null) message.setText(marked);
        });
    }

    @Override public boolean openLink(TextView message, float x, float y) {
        if (ChatLinks.openAt(message, x, y)) return true;
        MentionStyle name = ChatLinks.at(message, x, y, MentionStyle.class);
        // "@everyone" names nobody in particular.
        if (name == null || !PersonPage.account(name.person)) return false;
        android.text.Spanned text = (android.text.Spanned) message.getText();
        String shown = text.subSequence(text.getSpanStart(name), text.getSpanEnd(name)).toString();
        tagged(name.person, shown.startsWith("@") ? shown.substring(1) : shown);
        return true;
    }

    @Override public void open(String url) { ChatLinks.open(activity, url); }

    @Override public void openMap(String geoUri) { ChatLinks.openMap(activity, geoUri); }

    @Override public void contact(ReadableContent.Contact contact, int which) {
        if (which < 0) ChatLinks.addContact(activity, contact);
        else if (which < contact.details.size()) ChatLinks.reach(activity, contact.details.get(which));
    }

    @Override public void copy(String text) {
        setClip(android.content.ClipData.newPlainText("Message", text));
    }

    private boolean setClip(android.content.ClipData clip) {
        android.content.ClipboardManager board =
                (android.content.ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
        if (board == null) return false;
        try { board.setPrimaryClip(clip); }
        catch (RuntimeException refused) { note("Could not copy"); return false; }
        // Android 13 and later show their own confirmation.
        if (Build.VERSION.SDK_INT < 33) note("Copied");
        return true;
    }

    @Override public boolean canCopyFile(NativeInbox.Message row) {
        return !row.unsent && !disposed && !MessengerSyncState.signingOut && source.session() != 0
                && (row.kind == NativeInbox.KIND_IMAGE || row.kind == NativeInbox.KIND_VIDEO
                || row.kind == NativeInbox.KIND_AUDIO || row.kind == NativeInbox.KIND_DOCUMENT);
    }

    @Override public void copyFile(NativeInbox.Message row) {
        if (canCopyFile(row)) openPart(source.session(), row, null, Then.COPY);
    }

    /** Puts a file on the clipboard. The copy goes with its message, as one that was shared does. */
    private void copyFile(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, AttachmentExport copy) {
        MessageGone.Look there = stillThere(row, part);
        String inbox = inboxPath(), owner = account;
        MediaData mine = data.share();
        if (mine == null) { note("Could not copy"); return; }
        Context app = activity.getApplicationContext();
        try {
            files.execute(() -> {
                Uri uri = null;
                try { uri = SharedFileProvider.copy(app, mine, copy.name, copy.mime); }
                catch (IOException | RuntimeException failed) { /* Told below. */ }
                finally { mine.release(); }
                Uri ready = uri;
                activity.runOnUiThread(() -> {
                    if (ready == null) { note("Could not copy"); return; }
                    if (MessengerSyncState.signingOut) { SharedFileProvider.drop(app, ready); return; }
                    if (!setClip(new android.content.ClipData(copy.name, new String[] {copy.mime},
                            new android.content.ClipData.Item(ready)))) {
                        SharedFileProvider.drop(app, ready);
                        return;
                    }
                    if (copyWatch != null) copyWatch.stop();
                    copyWatch = dropWhenGone(app, ready, inbox, owner, there);
                });
            });
        } catch (RejectedExecutionException closing) { mine.release(); }
    }

    @Override public void shareText(String text) {
        try { ViewerActions.shareText(activity, text); }
        catch (RuntimeException refused) { note("Could not share"); }
    }

    /** The holder lets go when it closes, so the worker takes a share of its own. */
    private void saveToGallery(MediaData data, AttachmentExport copy) {
        MediaData mine = data.share();
        if (mine == null) { note("Could not save to gallery"); return; }
        String name = copy.galleryName(System.currentTimeMillis(), java.util.TimeZone.getDefault());
        android.content.ContentResolver resolver = activity.getContentResolver();
        try {
            files.execute(() -> {
                boolean saved;
                try { saved = ViewerActions.saveToGallery(resolver, mine, name, copy.mime); }
                finally { mine.release(); }
                activity.runOnUiThread(() -> note(saved ? "Saved to gallery" : "Could not save to gallery"));
            });
        } catch (RejectedExecutionException closing) { mine.release(); }
    }

    private void shareFile(NativeInbox.Message row, NativeWebSession.Part part, MediaData data,
            AttachmentExport copy) {
        MessageGone.Look there = stillThere(row, part);
        String inbox = inboxPath(), owner = account;
        MediaData mine = data.share();
        if (mine == null) { note("Could not share file"); return; }
        Context app = activity.getApplicationContext();
        try {
            files.execute(() -> {
                Uri uri = null;
                try { uri = SharedFileProvider.publish(app, mine, copy.name, copy.mime); }
                catch (IOException | RuntimeException failed) { /* Told below. */ }
                finally { mine.release(); }
                Uri ready = uri;
                activity.runOnUiThread(() -> {
                    if (ready == null) { note("Could not share file"); return; }
                    if (disposed || activity.isFinishing() || activity.isDestroyed() || MessengerSyncState.signingOut) {
                        SharedFileProvider.clear(app);
                        return;
                    }
                    try { ViewerActions.shareFile(activity, ready, copy.mime, copy.name); }
                    catch (RuntimeException refused) {
                        SharedFileProvider.clear(app);
                        note("Could not share file");
                        return;
                    }
                    if (shareWatch != null) shareWatch.stop();
                    shareWatch = dropWhenGone(app, ready, inbox, owner, there);
                });
            });
        } catch (RejectedExecutionException closing) { mine.release(); }
    }

    @Override public boolean canForward(NativeInbox.Message row) {
        if (row.unsent || row.event() || disposed || MessengerSyncState.signingOut || !senders.get().allowed()) return false;
        return row.kind == NativeInbox.KIND_TEXT ? NativeInboxController.hasQueryText(sentText(row))
                : row.kind != NativeInbox.KIND_OTHER && !NativeInbox.Message.unshown(row.kind)
                && source.session() != 0;
    }

    /** What a forwarded text message says: a card goes as its text and link. */
    private static String sentText(NativeInbox.Message row) {
        return row.card == null ? row.body : row.card.asText(row.body);
    }

    /** Text goes straight to the chat list. A file is opened first, and chosen when the message has several. */
    @Override public void forward(NativeInbox.Message row) {
        if (!canForward(row)) { note("This message can\u2019t be forwarded now"); return; }
        String text = sentText(row);
        if (row.kind == NativeInbox.KIND_TEXT)
            showForward(new ForwardFlow.Original(row.id), text, null, text, null, 1, null, null, () -> {}, () -> {});
        else openPart(source.session(), row, null, Then.FORWARD);
    }

    @Override public boolean supportsRemoval() { return true; }

    @Override public void removalKind(String thread, java.util.function.IntConsumer ready) {
        manager.removalKind(thread, ready);
    }

    @Override public void sealedPin(NativeInbox.Message row, java.util.function.Consumer<Boolean> ready) {
        manager.sealedPin(row.threadId, row.id, ready);
    }

    @Override public void removeMessage(NativeInbox.Message row, boolean deviceOnly) {
        if (!row.unsent) manager.removeMessage(row.threadId, row.id);
    }

    /**
     * Offers what another app shared. Returns why it cannot be offered, or null.
     *
     * @param closed told null when the person leaves the list, or why no file could be opened
     * @param released runs once after {@code closed} was told null and every pressed chat has ended
     */
    String share(CharSequence words, List<Uri> shared, String type, java.util.function.Consumer<String> closed,
            Runnable released) {
        if (disposed || MessengerSyncState.signingOut || !senders.get().allowed()) return "Sending is off.";
        if (shared.isEmpty()) {
            String text = ShareInput.text(words);
            if (text == null) return words == null ? "There is nothing to share." : "This text is empty or too long to send.";
            showForward(null, text, null, text, null, 1, null, null, () -> closed.accept(null), released);
            return null;
        }
        if (shared.size() > ShareInput.MAX_FILES) return "Share up to " + ShareInput.MAX_FILES + " files at a time.";
        for (Uri file : shared) if (!readable(file)) return shared.size() == 1 ? "This file can\u2019t be shared here."
                : "One of these files can\u2019t be shared here.";
        String caption = shared.size() == 1 ? ShareInput.caption(words) : "";
        if (caption == null) return "The shared caption is too long or invalid. Shorten it and share again.";
        LargeAttachment.Watch watch = new LargeAttachment.Watch();
        preparing.put(watch, null);
        files.execute(() -> {
            if (shared.size() > 1) shareSeveral(shared, type, watch, closed, released);
            else shareOne(shared.get(0), type, caption, watch, closed, released);
        });
        return null;
    }

    /** Told how far a large shared file is copied, and null when nothing is being copied. Main thread. */
    void preparing(java.util.function.Consumer<String> told) { shareProgress = told; }

    /** Worker only. {@link #readLarge} for a shared file, saying how far it is. */
    private LargePick sharedLarge(Uri uri, MediaForms.Described file, boolean sealed, LargeAttachment.Watch watch)
            throws IOException {
        Runnable tick = new Runnable() {
            @Override public void run() {
                if (disposed || shareProgress == null || !preparing.containsKey(watch)) return;
                String line = MediaProgress.line(watch.progress());
                shareProgress.accept("Preparing file\u2026" + (line == null ? "" : " " + line));
                voiceTick.postDelayed(this, 200);
            }
        };
        activity.runOnUiThread(tick);
        try {
            // The chat is not chosen yet, so up to the larger limit. Each chat's own limit is checked when pressed.
            return MediaForms.readLarge(activity, uri, file, LargeAttachment.ENCRYPTED, sealed, watch);
        } finally {
            voiceTick.removeCallbacks(tick);
        }
    }

    /** Main thread. The copies of a share are made; what follows needs no way to cancel. */
    private void sharePrepared(LargeAttachment.Watch watch) {
        preparing.remove(watch);
        if (shareProgress != null) shareProgress.accept(null);
    }

    private boolean readable(Uri file) {
        if (file == null) return false;
        String authority = ShareInput.authority(file.getAuthority());
        android.content.pm.ProviderInfo provider = null;
        try { if (authority != null) provider = activity.getPackageManager().resolveContentProvider(authority, 0); }
        catch (RuntimeException unavailable) { /* Refused below. */ }
        // A provider this app may not see is another app's; reading it still needs that app's permission.
        String owner = provider == null ? "" : provider.packageName;
        return ShareInput.readable(file.getScheme(), authority, owner, activity.getPackageName());
    }

    private void shareOne(Uri file, String type, String caption, LargeAttachment.Watch watch,
            java.util.function.Consumer<String> closed, Runnable released) {
        MediaForms.Opened opened = null;
        LargePick pick = null;
        VideoSends.Offered video = null;
        String refusal = null;
        try {
            MediaForms.Described described = MediaForms.describe(activity, file, type);
            long size = videos.flow.size(file, described.mime, described.title, described.size);
            if (VideoRules.wants(described.mime, described.title, size, LargeAttachment.PLAIN, false))
                video = sharedVideo(file, described, size, size <= LargeAttachment.ENCRYPTED, watch);
            else if (described.size > AttachmentInput.LIMIT) pick = sharedLarge(file, described, true, watch);
            else opened = MediaForms.open(activity, file, type);
        } catch (Exception | OutOfMemoryError unreadable) {
            refusal = VideoFlow.refusal(unreadable, LargeAttachment.ENCRYPTED);
        }
        MediaForms.Opened read = opened;
        LargePick large = pick;
        VideoSends.Offered converted = video;
        String why = refusal;
        activity.runOnUiThread(() -> {
            sharePrepared(watch);
            boolean gone = disposed || activity.isFinishing() || activity.isDestroyed();
            if (converted != null) {
                if (gone) { later(converted::release); return; }
                // A caption goes with every chat's form of it, or with none.
                boolean captioned = NativeSendFlow.File.supportsCaption(converted.as.mime)
                        || !converted.share.asItIs(true) && !converted.share.asItIs(false);
                if (!captioned && !caption.isEmpty()) note("Only the file will be shared. This format can\u2019t include a caption.");
                videos.offer(null, converted, captioned ? caption : null, converted.clean ? null : METADATA_WARNING,
                        () -> closed.accept(null), released);
                return;
            }
            if (read == null && large == null) {
                if (!gone) closed.accept(why != null ? why : "Choose a readable file");
                return;
            }
            if (gone) {
                if (read != null) Arrays.fill(read.raw, (byte)0);
                if (large != null) discard(large);
                return;
            }
            String mime = read != null ? read.mime : large.mime, title = read != null ? read.title : large.name;
            boolean supported = NativeSendFlow.File.supportsCaption(mime);
            if (!supported && !caption.isEmpty()) note("Only the file will be shared. This format can\u2019t include a caption.");
            String words = supported ? caption : null;
            AttachmentExport as = AttachmentExport.of(title, mime);
            String warning = (read != null ? read.clean : large.clean) ? null : METADATA_WARNING;
            Runnable left = () -> closed.accept(null);
            if (read != null) {
                offerFile(null, ShareInput.kind(mime), as, read.raw, false, words, warning, left, released,
                        read.raw.length, as.name);
                return;
            }
            String note = large.held == null ? null : ShareInput.routeNote(large.original);
            warning = warning == null ? note : note == null ? warning : warning + " " + note;
            if (large.picture != null)
                offerFile(null, ShareInput.kind(mime), as, large.picture, false, words, warning, left, released,
                        large.picture.length, as.name + " \u00b7 made smaller to "
                                + android.text.format.Formatter.formatFileSize(activity, large.picture.length));
            else offerLarge(null, as, large.held, words, warning, left, released);
        });
    }

    /**
     * Worker only. A shared video that not every chat takes as it is. With {@code hold} it is copied like any
     * large file, for the chats that do; else it is read where it lies.
     */
    private VideoSends.Offered sharedVideo(Uri uri, MediaForms.Described file, long size, boolean hold,
            LargeAttachment.Watch watch) throws IOException {
        if (!hold) return videos.offered(uri, file.title, file.mime, size, null, watch);
        LargePick pick = sharedLarge(uri, file, true, watch);
        VideoSends.Offered video = videos.offered(null, pick.name, pick.mime, size, pick.held, watch);
        video.clean = pick.clean;
        return video;
    }

    private static void discard(LargePick pick) {
        if (pick.held != null) pick.held.release();
        if (pick.picture != null) Arrays.fill(pick.picture, (byte)0);
    }

    /** One file of a share of several. */
    private static final class Shared {
        final AttachmentExport as;
        /** Its place in the spool, or -1 for one that is held on disk as it is. */
        final int spooled;
        final MediaData held;
        /** How long what is sent is, which each chat's limit applies to. */
        final long original;
        /** Set for a video that not every chat takes as it is. */
        final VideoSends.Offered video;

        Shared(AttachmentExport as, int spooled, MediaData held, long original) {
            this.as = as;
            this.spooled = spooled;
            this.held = held;
            this.original = original;
            video = null;
        }

        Shared(VideoSends.Offered video) {
            as = video.as;
            spooled = -1;
            held = null;
            original = video.share.original();
            this.video = video;
        }
    }

    /**
     * Copies every file while the other app\u2019s permission lasts, then keeps one at a time in memory. A large one is
     * held on disk, one copy after another, while there is room.
     */
    private void shareSeveral(List<Uri> shared, String type, LargeAttachment.Watch watch,
            java.util.function.Consumer<String> closed, Runnable released) {
        List<Shared> names = new ArrayList<>(shared.size());
        ShareSpool opened = null;
        Bitmap first = null;
        int marked = 0, smaller = 0;
        long largest = 0, held = 0;
        try {
            opened = new ShareSpool(new File(activity.getCacheDir(), "shared"));
            for (Uri file : shared) {
                if (disposed || watch.cancelled()) break;
                byte[] raw = null;
                try {
                    MediaForms.Described described = MediaForms.describe(activity, file, type);
                    boolean large = described.size > AttachmentInput.LIMIT;
                    String mime = described.mime, title = described.title;
                    boolean clean = true;
                    long original = described.size;
                    long size = videos.flow.size(file, mime, title, described.size);
                    if (VideoRules.wants(mime, title, size, LargeAttachment.PLAIN, false)) {
                        boolean hold = size <= LargeAttachment.ENCRYPTED && MediaFiles.keeps(MediaData.held(), held, size);
                        VideoSends.Offered video = sharedVideo(file, described, size, hold, watch);
                        if (hold) {
                            held = Math.max(held, size);
                            if (!video.clean) marked++;
                        }
                        names.add(new Shared(video));
                        continue;
                    }
                    if (large && !LargePicture.takes(mime, described.size)) {
                        if (!MediaFiles.keeps(MediaData.held(), held, described.size)) continue;
                        LargePick pick = sharedLarge(file, described, true, watch);
                        held = Math.max(held, pick.held.length());
                        largest = Math.max(largest, pick.held.length());
                        names.add(new Shared(AttachmentExport.of(pick.name, pick.mime), -1, pick.held,
                                pick.held.length()));
                        if (!pick.clean) marked++;
                        continue;
                    }
                    if (large) {
                        LargePick pick = sharedLarge(file, described, false, watch);
                        raw = pick.picture;
                        title = pick.name;
                        mime = pick.mime;
                        original = raw.length;
                        smaller++;
                    } else {
                        MediaForms.Opened read = MediaForms.open(activity, file, type);
                        raw = read.raw;
                        title = read.title;
                        mime = read.mime;
                        clean = read.clean;
                        original = raw.length;
                    }
                    AttachmentExport as = AttachmentExport.of(title, mime);
                    opened.add(raw);
                    names.add(new Shared(as, opened.count() - 1, null, original));
                    if (!clean) marked++;
                    if (first == null && as.mime.startsWith("image/")) first = sample(raw, 160);
                } catch (Exception | OutOfMemoryError unreadable) {
                    // Left out, and the list says so.
                } finally {
                    if (raw != null) Arrays.fill(raw, (byte)0);
                }
            }
        } catch (IOException full) { /* Told below. */ }
        ShareSpool spool = opened;
        Bitmap picture = first;
        int shrunk = smaller;
        String warning = marked == 0 ? null : marked == 1 ? "1 file may include location or other metadata."
                : marked + " files may include location or other metadata.";
        String route = ShareInput.routeNote(largest);
        StringBuilder lines = new StringBuilder(warning == null ? route == null ? "" : route
                : route == null ? warning : warning + " " + route);
        for (Shared one : names) {
            String line = one.video == null ? null : one.video.share.said();
            if (line != null) lines.append(lines.length() == 0 ? "" : "\n").append(one.as.name).append(": ").append(line);
        }
        String said = lines.length() == 0 ? null : lines.toString();
        activity.runOnUiThread(() -> {
            sharePrepared(watch);
            boolean gone = disposed || activity.isFinishing() || activity.isDestroyed();
            if (gone || watch.cancelled() || names.isEmpty()) {
                for (Shared one : names) {
                    if (one.held != null) one.held.release();
                    if (one.video != null) one.video.release();
                }
                if (spool != null) later(spool::close);
                if (!gone) closed.accept("None of these files could be opened. Each can be up to "
                        + LargeAttachment.ENCRYPTED / 1_000_000 + " MB.");
                return;
            }
            NativeSendFlow.File[] last = new NativeSendFlow.File[1]; // files thread
            NativeSendFlow.File[] lastVideo = new NativeSendFlow.File[1]; // main thread
            ForwardFlow.Files made = (index, kind, done) -> {
                Shared one = names.get(index);
                boolean encrypted = kind == NativeSendFlow.Kind.ENCRYPTED;
                wipe(lastVideo[0]);
                lastVideo[0] = null;
                if (one.video != null) {
                    videos.form(one.video, encrypted, file -> done.accept(lastVideo[0] = file));
                    return;
                }
                try {
                    files.execute(() -> {
                        wipe(last[0]);
                        last[0] = null;
                        byte[] raw = null;
                        try {
                            if (one.held != null) last[0] = heldForm(one.as, one.held, encrypted);
                            else {
                                raw = spool.read(one.spooled);
                                last[0] = forwardForm(ShareInput.kind(one.as.mime), one.as, raw, false, encrypted, null);
                            }
                        } catch (Exception | LinkageError | OutOfMemoryError failed) { /* Reported as no file. */ }
                        NativeSendFlow.File ready = last[0];
                        if (raw != null && (ready == null || ready.bytes != raw)) Arrays.fill(raw, (byte)0);
                        activity.runOnUiThread(() -> done.accept(ready));
                    });
                } catch (RejectedExecutionException closing) { done.accept(null); }
            };
            showForward(null, ShareInput.label(names.size(), shared.size(), shrunk), picture, null,
                    within(made, (index, encrypted) -> {
                        Shared one = names.get(index);
                        if (one.video != null) return one.video.share.cannot(encrypted);
                        return overLimit(one.original, encrypted);
                    }), names.size(), null, said,
                    () -> closed.accept(null), () -> {
                        for (Shared one : names) if (one.video != null) one.video.cancel();
                        later(() -> {
                            wipe(last[0]);
                            wipe(lastVideo[0]);
                            for (Shared one : names) {
                                if (one.held != null) one.held.release();
                                if (one.video != null) one.video.release();
                            }
                            spool.close();
                        });
                        released.run();
                    });
        });
    }

    /** Why a chat of one kind can never take a file, or null. */
    interface Cannot { String of(int index, boolean encrypted); }

    private static String overLimit(long length, boolean encrypted) {
        return length <= LargeAttachment.limit(encrypted) ? null
                : "Files up to " + sendLimit(encrypted) + " can be sent here";
    }

    /** {@code made}, leaving out of each chat what is over its limit. {@code original} is a file's full length. */
    private static ForwardFlow.Files within(ForwardFlow.Files made, java.util.function.IntToLongFunction original) {
        return within(made, (index, encrypted) -> overLimit(original.applyAsLong(index), encrypted));
    }

    static ForwardFlow.Files within(ForwardFlow.Files made, Cannot cannot) {
        return new ForwardFlow.Files() {
            @Override public void prepare(int index, NativeSendFlow.Kind kind,
                    java.util.function.Consumer<NativeSendFlow.File> done) {
                made.prepare(index, kind, done);
            }
            @Override public String cannot(int index, NativeSendFlow.Kind kind) {
                return cannot.of(index, kind == NativeSendFlow.Kind.ENCRYPTED);
            }
        };
    }

    /** After any preparation still running, which reads the same bytes. */
    void later(Runnable cleanup) {
        try { files.execute(cleanup); } catch (RejectedExecutionException closing) { cleanup.run(); }
    }

    static void wipe(NativeSendFlow.File file) {
        if (file == null) return;
        Arrays.fill(file.bytes, (byte)0);
        Arrays.fill(file.thumbnail, (byte)0);
        if (file.large != null) file.large.release();
    }

    void showForward(ForwardFlow.Original from, String label, Bitmap picture, String text, ForwardFlow.Files made,
            int count, String caption, String warning, Runnable closed, Runnable release) {
        if (forwarding != null) forwarding.dismiss();
        forwarding = new ForwardSheet(activity, account, palette, media::avatar, senders.get(), from, label,
                picture, text, made, count, caption, closed, release);
        forwarding.first(shareFirst);
        forwarding.warn(warning);
        forwarding.show();
    }

    /** Closes the list as its own key does. False where none is open. */
    boolean closeForward() {
        if (forwarding == null || !forwarding.open()) return false;
        forwarding.dismiss();
        return true;
    }

    /** The chat the next {@link #share} lists first. */
    void shareTo(NativeInbox.Message chat) { shareFirst = chat; }

    /**
     * Takes {@code data} over. What fits in memory goes from there, a larger file from the one it is in.
     *
     * @param heard what a voice message states about its sound, or null
     */
    private void forwardFile(ForwardFlow.Original from, NativeWebSession.Part part, String body, MediaData data, boolean loop, byte[] heard) {
        byte[] held = data.bytes();
        if (held != null) {
            byte[] raw = held.clone();
            data.release();
            AttachmentExport as = AttachmentExport.suggest(part.kind, AttachmentExport.filename(part, body), raw, loop);
            offerFile(from, part.kind, as, raw, loop, null, null, () -> {}, () -> {}, raw.length, as.name, heard);
            return;
        }
        AttachmentExport as = AttachmentExport.suggest(part.kind, AttachmentExport.filename(part, body), data.head(),
                loop);
        if (VideoRules.wants(as.mime, as.name, data.length(), LargeAttachment.PLAIN, false)) {
            forwardVideo(from, as, data);
            return;
        }
        if (!as.mime.startsWith("image/")) {
            offerLarge(from, as, data, null, null, () -> {}, () -> {});
            return;
        }
        // A large picture goes as a smaller one, as a picked one does.
        LargeAttachment.Watch watch = preparingBox();
        long original = data.length();
        try {
            copies.execute(() -> {
                LargePicture.Made made = null;
                Throwable failure = null;
                try { made = LargePicture.make(data, PictureCodec.ANDROID, watch::cancelled); }
                catch (Exception | OutOfMemoryError failed) { failure = failed; }
                finally { data.release(); }
                LargePicture.Made ready = made;
                String refusal = failure == null ? null : LargePick.refusal(failure, LargeAttachment.ENCRYPTED);
                activity.runOnUiThread(() -> {
                    prepared(watch);
                    boolean gone = disposed || watch.cancelled() || activity.isFinishing() || activity.isDestroyed();
                    if (ready == null || gone) {
                        if (ready != null) Arrays.fill(ready.bytes, (byte)0);
                        else if (!gone && refusal != null) note(refusal);
                        return;
                    }
                    AttachmentExport smaller = AttachmentExport.of(PhotoEdit.name(as.name, "image/jpeg"),
                            "image/jpeg");
                    // The smaller picture is what is sent, so no chat's limit is about the received one.
                    offerFile(from, NativeInbox.KIND_IMAGE, smaller, ready.bytes, false, null, null, () -> {},
                            () -> {}, ready.bytes.length, smaller.name + " \u00b7 made smaller from "
                                    + android.text.format.Formatter.formatFileSize(activity, original));
                });
            });
        } catch (RejectedExecutionException closing) {
            prepared(watch);
            data.release();
        }
    }

    /** A received video that is over some chats' limit. Takes {@code data} over. */
    private void forwardVideo(ForwardFlow.Original from, AttachmentExport as, MediaData data) {
        LargeAttachment.Watch watch = preparingBox();
        // Only read here, so it does not wait for a video that is being converted.
        try {
            files.execute(() -> {
                VideoSends.Offered video = null;
                String refusal = null;
                try { video = videos.offered(null, as.name, as.mime, -1, data, watch); }
                catch (Exception | OutOfMemoryError failed) {
                    refusal = VideoFlow.refusal(failed, LargeAttachment.ENCRYPTED);
                }
                VideoSends.Offered ready = video;
                String why = refusal;
                activity.runOnUiThread(() -> {
                    prepared(watch);
                    boolean gone = gone() || watch.cancelled();
                    if (ready == null) {
                        if (!gone && why != null) note(why);
                    } else if (gone) later(ready::release);
                    else videos.offer(from, ready, null, null, () -> {}, () -> {});
                });
            });
        } catch (RejectedExecutionException closing) {
            prepared(watch);
            data.release();
        }
    }

    /**
     * {@code raw} is kept until the sheet is done with it, because each route needs its own form of the file.
     * {@code original} is the length each chat\u2019s limit applies to.
     */
    private void offerFile(ForwardFlow.Original from, int kind, AttachmentExport as, byte[] raw, boolean loop, String caption,
            String warning, Runnable closed, Runnable released, long original, String label) {
        offerFile(from, kind, as, raw, loop, caption, warning, closed, released, original, label, null);
    }

    private void offerFile(ForwardFlow.Original from, int kind, AttachmentExport as, byte[] raw, boolean loop, String caption,
            String warning, Runnable closed, Runnable released, long original, String label, byte[] heard) {
        NativeSendFlow.File[] made = new NativeSendFlow.File[2];
        Runnable wipe = () -> {
            Arrays.fill(raw, (byte)0);
            for (NativeSendFlow.File file : made) wipe(file);
        };
        Bitmap picture = null;
        if (as.mime.startsWith("image/")) {
            try { picture = sample(raw, 160); } catch (OutOfMemoryError exhausted) { /* The label is enough. */ }
        }
        ForwardFlow.Files forms = (index, route, done) -> {
            int slot = route == NativeSendFlow.Kind.ENCRYPTED ? 1 : 0;
            try {
                files.execute(() -> {
                    try { if (made[slot] == null) made[slot] = forwardForm(kind, as, raw, loop, slot == 1, heard); }
                    catch (Exception | LinkageError | OutOfMemoryError failed) { /* Reported as no file. */ }
                    activity.runOnUiThread(() -> done.accept(made[slot]));
                });
            } catch (RejectedExecutionException closing) { done.accept(null); }
        };
        showForward(from, label, picture, null, within(forms, index -> original), 1, caption, warning, closed,
                () -> {
                    later(wipe);
                    released.run();
                });
    }

    /**
     * {@link #offerFile} for a file on disk: every chat gets it from the same private file, one after another.
     * Takes {@code data} over.
     */
    private void offerLarge(ForwardFlow.Original from, AttachmentExport as, MediaData data, String caption, String warning,
            Runnable closed, Runnable released) {
        NativeSendFlow.File[] made = new NativeSendFlow.File[2];
        long length = data.length();
        ForwardFlow.Files forms = (index, route, done) -> {
            int slot = route == NativeSendFlow.Kind.ENCRYPTED ? 1 : 0;
            try {
                files.execute(() -> {
                    try { if (made[slot] == null) made[slot] = heldForm(as, data, slot == 1); }
                    catch (Exception | LinkageError | OutOfMemoryError failed) { /* Reported as no file. */ }
                    activity.runOnUiThread(() -> done.accept(made[slot]));
                });
            } catch (RejectedExecutionException closing) { done.accept(null); }
        };
        String label = as.name + " \u00b7 " + android.text.format.Formatter.formatFileSize(activity, length);
        showForward(from, label, null, null, within(forms, index -> length), 1, caption, warning, closed, () -> {
            later(() -> {
                for (NativeSendFlow.File file : made) wipe(file);
                data.release();
            });
            released.run();
        });
    }

    /** One route\u2019s form of a file held on disk, with its own hold on it. Worker only. */
    NativeSendFlow.File heldForm(AttachmentExport as, MediaData data, boolean encrypted) throws IOException {
        String mime = as.mime.startsWith("audio/") ? ForwardFlow.audioMime(as.mime, data.head(), encrypted) : as.mime;
        if (encrypted && as.mime.startsWith("audio/")) {
            NativeSendFlow.File heard = SoundNote.make(activity, as.name, into -> into.setDataSource(ChatPlayer.source(data)), null);
            if (heard != null) return heard;
        }
        MediaData mine = data.share();
        if (mine == null) throw new IOException("Attachment no longer held");
        return MediaForms.diskForm(as.name, mime, mine, encrypted);
    }

    private NativeSendFlow.File forwardForm(int kind, AttachmentExport as, byte[] raw, boolean loop, boolean encrypted,
            byte[] heard)
            throws Exception {
        if (as.mime.startsWith("audio/")) {
            String mime = ForwardFlow.audioMime(as.mime, raw, encrypted);
            if (encrypted && !mime.startsWith("audio/")) {
                NativeSendFlow.File note = SoundNote.make(activity, as.name, into -> into.setDataSource(ChatPlayer.source(raw)), null);
                if (note != null) return note;
            }
            boolean voice = !"application/octet-stream".equals(mime)
                    && (encrypted || kind == NativeInbox.KIND_VOICE && !"audio/ogg".equals(mime)
                        && !"audio/mpeg".equals(mime) && !"audio/wav".equals(mime));
            return new NativeSendFlow.File(as.name, mime, raw, false, false, voice, 0, 0,
                    voice && encrypted ? VoiceRecorder.shapeOf(heard, () -> soundLength(raw)) : new byte[0]);
        }
        boolean sticker = kind == NativeInbox.KIND_STICKER && "image/webp".equals(as.mime);
        return MediaForms.encode(activity, raw, as.name, as.mime, encrypted, sticker, loop).file;
    }

    /** How long a sound file plays, in milliseconds, or 0 when Android cannot tell. Worker only. */
    private static long soundLength(byte[] raw) {
        android.media.MediaMetadataRetriever reader = new android.media.MediaMetadataRetriever();
        try {
            reader.setDataSource(ChatPlayer.source(raw));
            String millis = reader.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_DURATION);
            return millis == null ? 0 : Long.parseLong(millis);
        } catch (RuntimeException unreadable) {
            return 0;
        } finally {
            try { reader.release(); } catch (IOException | RuntimeException ignored) { /* Nothing is left open. */ }
        }
    }

    @Override public void call(String thread, boolean video) { CallHandoff.call(activity, account, thread, video); }

    @Override public void viewed(String thread, String messageId) {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        if (disposed || MessengerSyncState.signingOut || !MessengerSyncState.seen(screen)
                || now.rejected() || !account.equals(now.account)) return;
        if (now.live() && now.handle != 0) {
            NativeWebSession.viewedNative(now.handle, thread, messageId);
            return;
        }
        // A failed network worker may already have exited. Pin the local-only decision
        // at the time of viewing, even if the session reconnects before the write.
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> NativeWebSession.viewed(path, account, thread, messageId, now));
        } catch (RejectedExecutionException full) { /* Leave the badge for the next visit. */ }
    }

    @Override public boolean connected() {
        return handle() != 0 && MessengerSyncState.get().canSend(NativeSendFlow.Kind.PLAIN);
    }

    @Override public void askUnsent(String words, Runnable again, Runnable delete) {
        AlertDialog.Builder question = new ChatQuestion(activity).setTitle("Message not sent").setMessage(words.isEmpty() ? null : words)
                .setNegativeButton("Delete", (d, which) -> delete.run()).setNeutralButton("Cancel", null);
        if (again != null) question.setPositiveButton("Try again", (d, which) -> again.run());
        show(question.create());
    }

    @Override public String connectionLine() { return MessengerSyncState.get().connectionLine(); }

    @Override public boolean reconnect() {
        return !disposed && (MessengerSyncState.get().phase == MessengerSyncState.Phase.STARTING
                || MessengerSyncService.hurry());
    }

    @Override public List<String> recentSearches() { return RecentSearches.list(activity, account); }

    @Override public void rememberSearch(String thread) {
        if (!disposed && !MessengerSyncState.signingOut) RecentSearches.add(activity, account, thread);
    }

    @Override public void forgetSearch(String thread) { RecentSearches.remove(activity, account, thread); }

    @Override public List<Stories.Person> stories() { return stories.people(); }
    @Override public boolean storiesComing() { return stories.coming(); }
    @Override public void storiesLeft() { stories.left(); }

    @Override public void openNote(Stories.Person person, java.util.function.Consumer<String> message) {
        stories.openNote(person, message);
    }

    @Override public void openStory(Stories.Person person, List<Stories.Person> row,
            java.util.function.Consumer<String> message) { stories.open(person, row, message); }

    @Override public void opens(java.util.function.Consumer<String> open) { openChat = open; }

    @Override public long askOlder(String thread, long shownMs) {
        long session = handle();
        if (session == 0) return NativeHistory.UNAVAILABLE;
        return thread == null ? NativeHistory.askChatsNative(session, shownMs)
                : NativeHistory.askNative(session, thread, shownMs);
    }

    @Override public long askSealed(String thread, long shownMs) {
        long session = handle();
        return session == 0 ? NativeHistory.UNAVAILABLE : NativeRestore.askNative(session, thread, shownMs);
    }

    @Override public long sealedState(String thread) {
        long session = handle();
        return session == 0 ? NativeHistory.UNAVAILABLE : NativeRestore.olderNative(session, thread);
    }

    @Override public int findMessage(String thread, String id, boolean ask) {
        long session = handle();
        return session == 0 ? NativeHistory.GONE : NativeHistory.messageNative(session, thread, id, ask);
    }

    /** The session of the last server search made here, or 0 before one. */
    private long searchedOn;

    private long searchSession() {
        long session = handle();
        return searchedOn == 0 || session == searchedOn ? session : 0;
    }

    @Override public boolean searchesServer() { return true; }

    @Override public long searchServer(String thread, String query) {
        long session = handle();
        if (session == 0) return 0;
        searchedOn = session;
        return NativeSearch.searchNative(session, thread, query);
    }

    @Override public String[] serverSearchResult(long search) {
        long session = searchSession();
        return session == 0 ? new String[] {"failed", "0"} : NativeSearch.resultNative(session, search);
    }

    @Override public boolean serverSearchMore(long search) {
        long session = searchSession();
        return session != 0 && NativeSearch.moreNative(session, search);
    }

    @Override public void endServerSearch(long search) {
        long session = searchSession();
        if (session != 0 && search != 0) NativeSearch.closeNative(session, search);
    }

    @Override public long olderState(String thread) {
        long session = handle();
        if (session == 0) return NativeHistory.UNAVAILABLE;
        return thread == null ? NativeHistory.chatsStateNative(session) : NativeHistory.stateNative(session, thread);
    }

    @Override public long[] around(String thread, long topMs, long atMs, long bottomMs) {
        long session = handle();
        return session == 0 ? null : NativeHistory.aroundNative(session, thread, topMs, atMs, bottomMs);
    }

    @Override public String[] typing(String thread) {
        long session = handle();
        return session != 0 ? NativeWebSession.typingNative(session, thread) : null;
    }

    @Override public String[] typingThreads() {
        long session = handle();
        return session != 0 ? NativeWebSession.typingThreadsNative(session) : null;
    }

    @Override public void heldActions(String thread, LinearLayout column, Runnable refresh) {
        if (!disposed) manager.heldActions(thread, column, refresh);
    }

    @Override public void restrictedLine(String thread, LinearLayout column, Runnable refresh) {
        if (!disposed) manager.restrictedLine(thread, column, refresh);
    }

    @Override public void jumps(java.util.function.Consumer<NativeInbox.Message> open) { showInChat = open; }

    private void sharedMedia(String thread) {
        if (disposed || activity.isFinishing() || activity.isDestroyed() || MessengerSyncState.signingOut
                || sharedMedia != null) return;
        sharedMedia = new SharedMediaScreen(activity, account, thread, palette, new SharedMediaScreen.Host() {
            public long handle() { return source.session(); }
            public long stamp(NativeInbox.Message row) { return mediaStamp(row); }
            public <V extends ImageView & ChatMedia.Tile> boolean tile(V view, NativeInbox.Message row, long stamp) {
                return media.tile(view, row, stamp);
            }
            public void drop(ImageView view) { media.drop(view); }
            public NativeWebSession.Part[] parts(long session, NativeInbox.Message row) {
                return source.parts(session, row);
            }
            public long size(long session, NativeInbox.Message row) { return source.size(session, row); }
            public void open(NativeInbox.Message row, java.util.List<NativeInbox.Message> around) {
                viewerAround = around;
                openMedia(row);
            }
            public void showInChat(NativeInbox.Message row) {
                if (details != null) details.dismiss();
                if (!disposed && showInChat != null) showInChat.accept(row);
            }
        }, () -> sharedMedia = null);
        sharedMedia.show();
    }

    private void pinnedMessages(String thread) {
        if (disposed || activity.isFinishing() || activity.isDestroyed() || MessengerSyncState.signingOut
                || pinned != null) return;
        pinned = new PinnedMessagesScreen(activity, account, thread, palette, new PinnedMessagesScreen.Host() {
            public boolean gone() { return manager.deleted(thread); }
            public void showInChat(NativeInbox.Message row) {
                closeDetails();
                if (!disposed && showInChat != null) showInChat.accept(row);
            }
            public void unpin(String id) {
                if (!disposed && !MessengerSyncState.signingOut) manager.pin(thread, id, false);
            }
            public boolean coming(boolean ask) {
                long session = handle();
                return session != 0 && NativeHistory.pinsNative(session, thread, ask);
            }
        }, () -> pinned = null);
        pinned.show();
    }

    @Override public android.view.View pollCard(String thread, String[] poll, PollChoice.Faces faces, int accent) {
        return disposed ? null : polls.card(thread, poll, faces, accent);
    }

    @Override public void pollVoters(Polls.Choice choice) {
        if (!disposed) polls.showVoters(choice, this::savedPerson);
    }

    private void savedPerson(android.widget.TextView circle, String person) {
        media.savedAvatar(circle, NativeInboxAdapter.PERSON + person);
    }

    @Override public void details(String thread, Runnable refresh, Runnable search) {
        if (thread == null || disposed || details != null || MessengerSyncState.signingOut) return;
        detailsThread = thread;
        ChatDetailsScreen.Host host = detailsHost(thread, refresh, search);
        host.chat(chat -> chatHeading(thread, title -> {
            if (details != null || !thread.equals(detailsThread)) return;
            if (activity.isFinishing() || activity.isDestroyed()) {
                detailsThread = null;
                bringBackViewer();
                return;
            }
            details = new ChatDetailsScreen(activity, account, palette, host, () -> {
                details = null;
                detailsThread = null;
            });
            details.show(chat, title);
            // What was opened from the details goes over them.
            bringBackViewer();
        }));
    }

    /** The chat whose details are open, to bring them back after a rotation. */
    String detailsThread() { return detailsThread; }

    /** For a jump made from outside, such as a notification, which must not leave another chat's details on top. */
    void closeDetails() {
        person.dismiss();
        if (pinned != null) pinned.dismiss();
        if (keys != null) keys.dismiss();
        if (details != null) details.dismiss();
        detailsThread = null;
    }

    /** What runs after a change to a chat: its screen underneath first, so that a removed chat is left. */
    private Runnable after(String thread, Runnable refresh) {
        return () -> {
            refresh.run();
            if (details != null && thread.equals(detailsThread)) details.refresh();
        };
    }

    private ChatDetailsScreen.Host detailsHost(String thread, Runnable refresh, Runnable search) {
        Runnable changed = after(thread, refresh);
        return new ChatDetailsScreen.Host() {
            /** This chat's receipt switch, read with the chat so that both are of one moment. */
            private Boolean receiptsOff;
            private Boolean pinnedHere;
            private Long timer;
            private boolean itself;

            public void chat(java.util.function.Consumer<ChatManageFlow.Chat> done) {
                // Asked first, on the one thread that also reads the chat: known before its rows are made.
                ownChat(thread, () -> itself = true);
                manager.load(thread, chat -> readReceiptsOff(thread, off -> readPin(thread, pin ->
                        readTimer(thread, setting -> {
                    receiptsOff = off;
                    pinnedHere = pin;
                    timer = setting;
                    done.accept(chat);
                }))));
            }
            public void name(java.util.function.Consumer<String> done) { chatHeading(thread, done); }
            public ChatDetails details(ChatManageFlow.Chat chat) {
                NativeSendSetting.Store switches = NativeSendSetting.of(activity.getSharedPreferences(
                        MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE));
                ChatDetails.Local local = new ChatDetails.Local(receiptsOff, NativeSendSetting.allowed(switches, account),
                                NativeSendSetting.sharesActivity(switches, account), alerts.mentionsWhenMuted(thread),
                                pinnedHere, timer);
                local.itself = itself;
                return ChatDetails.of(chat, alerts.muted(thread), quickEmoji(thread), System.currentTimeMillis(), local);
            }
            public void avatar(TextView view) { media.avatar(view, thread); }
            public int pictureColor() { return NativeInboxAdapter.avatarColor(thread); }
            public int accent() { return WebChatTools.this.accent(thread); }
            public boolean gone() { return manager.deleted(thread); }
            public void run(ChatDetails.Item item, ChatManageFlow.Chat chat) {
                choose(item, thread, chat, changed, () -> {
                    if (details != null) details.dismiss();
                    search.run();
                });
            }
        };
    }

    @Override public void opened(String thread) {
        away.opened();
        looks.opened(thread);
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                if (NativeWebSession.openedNative(path, account, thread)) NativeInbox.Changes.publish(path, account);
            });
        } catch (RejectedExecutionException busy) { /* The mark stays until the chat is opened again. */ }
    }

    private String inboxPath() {
        return new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
    }

    /** Null when the saved choice cannot be read, which leaves the row out. */
    private void readReceiptsOff(String thread, java.util.function.Consumer<Boolean> done) {
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                int state = NativeWebSession.receiptsOffNative(path, account, thread);
                activity.runOnUiThread(() -> done.accept(state < 0 ? null : state == 1));
            });
        } catch (RejectedExecutionException busy) { done.accept(null); }
    }

    /** The chat's disappearing setting, or null when it cannot be asked for, which leaves the row out. */
    private void readTimer(String thread, java.util.function.Consumer<Long> done) {
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                long setting = NativeExpiry.settingNative(path, account, thread);
                activity.runOnUiThread(() -> done.accept(setting));
            });
        } catch (RejectedExecutionException busy) { done.accept(null); }
    }

    private void setReceiptsOff(String thread, boolean off, Runnable changed) {
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                boolean saved = NativeWebSession.setReceiptsOffNative(path, account, thread, off);
                if (saved) NativeInbox.Changes.publish(path, account);
                activity.runOnUiThread(() -> {
                    if (disposed) return;
                    if (!saved) note("Could not change read receipts");
                    changed.run();
                });
            });
        } catch (RejectedExecutionException busy) { note("Could not change read receipts"); }
    }

    /** For the sample app only. See {@link ChatManager#answers}. */
    void sampleAnswers(java.util.function.UnaryOperator<ChatManageFlow.Port> around) { manager.answers(around); }

    /** This device's mark first; a new mark is then asked for on the account where that can be done. */
    private void markUnread(String thread, boolean unread, ChatManageFlow.Chat chat) {
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                boolean saved = NativeWebSession.markUnread(path, account, thread, unread);
                if (!saved) {
                    activity.runOnUiThread(() -> { if (!disposed) note("Could not mark this chat"); });
                } else if (unread) {
                    activity.runOnUiThread(() -> {
                        if (!disposed && !MessengerSyncState.signingOut) manager.markUnread(thread, chat);
                    });
                }
            });
        } catch (RejectedExecutionException busy) { note("Could not mark this chat"); }
    }

    @Override public void heldMenu(String thread, boolean unread, Runnable refresh, Runnable search,
            java.util.function.Consumer<ChatPreview.Menu> ready) {
        if (thread == null || disposed) return;
        manager.load(thread, chat -> readPin(thread, pin -> {
            if (disposed || MessengerSyncState.signingOut) return;
            Runnable changed = after(thread, refresh);
            List<ChatDetails.Item> items = ChatDetails.held(chat, alerts.muted(thread), unread,
                    System.currentTimeMillis(), manager.sendingAllowed(), pin,
                    alerts.previews() && Bubbles.supported(activity) && Bubbles.chosen(activity));
            ready.accept(new ChatPreview.Menu(chat == null ? "" : chat.shownName(), items, this::menuIcon, item -> {
                if (disposed || MessengerSyncState.signingOut) return;
                if (item.action == ChatDetails.Action.DETAILS) details(thread, refresh, search);
                else choose(item, thread, chat, changed, search);
            }));
        }));
    }

    /** The menu without the preview, for a press in the list that names no chat to look at. */
    @Override public void listMenu(String thread, boolean unread, Runnable refresh, Runnable search) {
        heldMenu(thread, unread, refresh, search, menu -> {
            String[] labels = new String[menu.items.size()];
            for (int i = 0; i < labels.length; i++) labels[i] = menu.items.get(i).label;
            show(new ChatQuestion(activity).setTitle(menu.name.isEmpty() ? ChatPreview.TITLE : menu.name)
                    .setItems(labels, (d, index) -> menu.choose.accept(menu.items.get(index)))
                    .setNegativeButton("Cancel",null).create());
        });
    }

    private Drawable menuIcon(ChatDetails.Item item) {
        return ChatHeaderIcon.drawable(icon(item), item.danger ? palette.danger : palette.ink);
    }

    private static ChatHeaderIcon.Icon icon(ChatDetails.Item item) {
        switch (item.id) {
            case ACCEPT: return ChatHeaderIcon.Icon.TICK;
            case PIN: return item.action == ChatDetails.Action.UNPIN_CHAT ? ChatHeaderIcon.Icon.UNPIN
                    : ChatHeaderIcon.Icon.PUSHPIN;
            case ARCHIVE: return item.option == ChatManageFlow.Option.UNARCHIVE ? ChatHeaderIcon.Icon.UNARCHIVE
                    : ChatHeaderIcon.Icon.ARCHIVE;
            case MUTE: return "Unmute".equals(item.label) ? ChatHeaderIcon.Icon.BELL : ChatHeaderIcon.Icon.BELL_OFF;
            case GROUP: return ChatHeaderIcon.Icon.PEOPLE;
            case BUBBLE: return ChatHeaderIcon.Icon.BUBBLE;
            case MARK: return item.action == ChatDetails.Action.MARK_READ ? ChatHeaderIcon.Icon.MAIL_OPEN
                    : ChatHeaderIcon.Icon.MAIL;
            case RESTRICT: return ChatHeaderIcon.Icon.RESTRICT;
            case BLOCK: return ChatHeaderIcon.Icon.BLOCK;
            case DELETE: return ChatHeaderIcon.Icon.TRASH;
            case LEAVE: return ChatHeaderIcon.Icon.LOG_OUT;
            default: return ChatHeaderIcon.Icon.INFO;
        }
    }

    @Override public void preview(View shade, View card, View menu) {
        // Nothing stands on the bottom edge here, so the shade goes on under the navigation bar.
        activity.getWindow().setNavigationBarColor(NativeLook.overNative(Color.BLACK, palette.background, 0x99));
        FullScreen.footIcons(activity.getWindow(), true);
        PageMotion.preview(shade, card, menu);
    }

    @Override public void previewed() { looks.leave(); }

    /** Null when the pin cannot be read, which offers neither Pin nor Unpin. */
    private void readPin(String thread, java.util.function.Consumer<Boolean> done) {
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                int state = NativeWebSession.chatPinnedNative(path, account, thread);
                activity.runOnUiThread(() -> done.accept(state < 0 ? null : state == 1));
            });
        } catch (RejectedExecutionException busy) { done.accept(null); }
    }

    @Override public boolean activeNow(String thread) {
        return ChatPresence.latest().active(thread, System.currentTimeMillis());
    }

    @Override public boolean activePerson(String thread) {
        return activeNow(thread) && !ChatPresence.latest().group(thread);
    }

    @Override public int activeMinutes(String thread) {
        return ChatPresence.latest().minutes(thread, System.currentTimeMillis());
    }

    @Override public String lastActive(String thread) {
        return ChatPresence.latest().line(thread, System.currentTimeMillis());
    }

    private void pinChat(String thread, boolean pin, Runnable changed) {
        String path = inboxPath();
        String failed = pin ? "Couldn\u2019t pin this chat" : "Couldn\u2019t unpin this chat";
        try {
            NativeInbox.execute(() -> {
                boolean saved = NativeWebSession.pinChat(path, account, thread, pin);
                activity.runOnUiThread(() -> {
                    if (disposed) return;
                    if (!saved) note(failed);
                    changed.run();
                });
            });
        } catch (RejectedExecutionException busy) { note(failed); }
    }

    /** Says a refusal the session has not said yet. */
    @Override public void statusMoved(java.util.function.Supplier<List<String>> shown) {
        long session = handle();
        if (disposed) return;
        presence.tick(session, screen != null && MessengerSyncState.watching(screen),
                MessengerSyncState.get().live(), shown);
        if (session == 0) return;
        int refused = NativeWebSession.chatPinRefusedNative(session);
        if (refused != 0) {
            note(refused == 1 ? "Couldn\u2019t pin this chat" : "Couldn\u2019t unpin this chat");
            if (details != null) details.refresh();
        }
    }

    @Override public void listAction(String thread, SwipeRow.Act act, boolean unread, Runnable refresh,
            Runnable search) {
        if (thread == null || disposed) return;
        manager.load(thread, chat -> {
            if (disposed || MessengerSyncState.signingOut) return;
            ChatDetails.Item item = ChatDetails.of(ChatDetails.menu(chat, alerts.muted(thread), unread,
                    System.currentTimeMillis(), manager.sendingAllowed()), act.item, act.option);
            // Not offered for this chat: the menu shows what is.
            if (item == null) listMenu(thread, unread, refresh, search);
            else choose(item, thread, chat, after(thread, refresh), search);
        });
    }

    /** Reads what is saved about a person, then shows their page over whatever asked for it. */
    private void openPerson(String id, String saved) {
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                PersonPage read = PersonPage.parse(NativePeople.personNative(path, account, id));
                String chat = NativePeople.findChatNative(path, account, id);
                activity.runOnUiThread(() -> {
                    if (disposed || MessengerSyncState.signingOut || activity.isFinishing() || activity.isDestroyed())
                        return;
                    if (read == null) {
                        note("Could not open this profile");
                        return;
                    }
                    person.show(id, read, chat, saved);
                });
            });
        } catch (RejectedExecutionException busy) { note("Could not open this profile"); }
    }

    @Override public void person(View picture, String id, String name, String thread) {
        if (disposed || MessengerSyncState.signingOut || !PersonPage.account(id)) return;
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                PersonPage read = PersonPage.parse(NativePeople.personNative(path, account, id));
                String chat = NativePeople.findChatNative(path, account, id);
                ChatManageFlow.Chat facts = chat == null ? null
                        : ChatManageFlow.Chat.parse(NativeChatManager.infoNative(path, account, chat));
                activity.runOnUiThread(() -> {
                    if (disposed || MessengerSyncState.signingOut || activity.isFinishing() || activity.isDestroyed()
                            || !picture.isAttachedToWindow()) return;
                    if (read == null) note("Could not open this profile");
                    else personMenu(picture, id, name, read, chat, thread, facts);
                });
            });
        } catch (RejectedExecutionException busy) { note("Could not open this profile"); }
    }

    /** Messenger's menu at the picture beside someone's message. */
    private void personMenu(View picture, String id, String name, PersonPage read, String chat, String thread,
            ChatManageFlow.Chat facts) {
        boolean blockable = facts != null && manager.sendingAllowed()
                && ChatManageFlow.options(facts).contains(ChatManageFlow.Option.BLOCK);
        PersonMenu.show(activity, picture, read.menu(chat != null, thread.equals(chat), blockable), palette, label -> {
            if (disposed || MessengerSyncState.signingOut) return;
            switch (label) {
                case PersonPage.SEND:
                    if (chat != null) jumpTo(chat); else find(id, read.name);
                    break;
                case PersonPage.PROFILE: openPerson(id, name); break;
                case PersonPage.AUDIO: call(chat, false); break;
                case PersonPage.VIDEO: call(chat, true); break;
                case PersonPage.BLOCK: manager.choose(ChatManageFlow.Option.BLOCK, chat, facts, () -> {}); break;
                default: break;
            }
        });
    }

    /** The short menu at someone's name in a message. {@code shown} is what the message calls them. */
    private void tagged(String id, String shown) {
        if (disposed || MessengerSyncState.signingOut) return;
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                PersonPage read = PersonPage.parse(NativePeople.personNative(path, account, id));
                String chat = NativePeople.findChatNative(path, account, id);
                activity.runOnUiThread(() -> {
                    if (disposed || MessengerSyncState.signingOut) return;
                    if (read == null) {
                        note("Could not open this profile");
                        return;
                    }
                    String[] labels = read.tagged(chat != null, id.equals(account)).toArray(new String[0]);
                    show(new ChatQuestion(activity).setTitle(read.name.isEmpty() ? shown : read.name)
                            .setItems(labels, (d, index) -> {
                                if (disposed || MessengerSyncState.signingOut) return;
                                if (PersonPage.PROFILE.equals(labels[index])) openPerson(id, shown);
                                else if (chat != null) jumpTo(chat);
                                else find(id, read.name);
                            }).create());
                });
            });
        } catch (RejectedExecutionException busy) { note("Could not open this profile"); }
    }

    /** Looks for a person there is no chat with yet, by their own name: a nickname finds nobody. */
    private void find(String id, String name) { compose(name, id, this::jumpTo); }

    @Override public void profile(String thread, java.util.function.Consumer<Runnable> open) {
        if (disposed || thread == null || MessengerSyncState.signingOut) return;
        try {
            NativeInbox.execute(() -> {
                String peer = CallHandoff.peerOf(activity, account, thread);
                if (peer != null) activity.runOnUiThread(() -> {
                    if (!disposed) open.accept(() -> openPerson(peer, ""));
                });
            });
        } catch (RejectedExecutionException busy) { /* The chat's info has the page as well. */ }
    }

    @Override public void ownChat(String thread, Runnable yes) {
        if (disposed || thread == null || MessengerSyncState.signingOut) return;
        try {
            NativeInbox.execute(() -> {
                if (CallHandoff.itself(activity, account, thread)) activity.runOnUiThread(() -> {
                    if (!disposed) yes.run();
                });
            });
        } catch (RejectedExecutionException busy) { /* The call keys stay; they only open Messenger. */ }
    }

    /** Leaves the screens above the chat list, then opens a chat. */
    private void jumpTo(String thread) {
        manager.closeMembers();
        closeDetails();
        if (openChat != null) openChat.accept(thread);
    }

    private final class PersonHost implements PersonScreen.Host {
        public void picture(TextView view, String id) { media.avatar(view, NativeInboxAdapter.PERSON + id); }
        public void find(String id, String name) {
            if (disposed) return;
            manager.closeMembers();
            closeDetails();
            WebChatTools.this.find(id, name);
        }
        public void openChat(String thread) { if (!disposed) jumpTo(thread); }
        public void call(String thread, boolean video) { if (!disposed) WebChatTools.this.call(thread, video); }
        public void newGroup(String id, String name) {
            if (disposed) return;
            manager.closeMembers();
            closeDetails();
            manager.newGroup(opened -> { if (!disposed && openChat != null) openChat.accept(opened); }, id, name);
        }
    }

    /** A tap on a row or button. One with two versions asks which first, saying whom each affects. */
    private void choose(ChatDetails.Item item, String thread, ChatManageFlow.Chat chat, Runnable changed,
            Runnable search) {
        if (disposed || MessengerSyncState.signingOut) return;
        if (item.action == null) {
            String[] labels = new String[item.choices.size()];
            for (int i = 0; i < labels.length; i++) labels[i] = item.choices.get(i).label;
            show(new ChatQuestion(activity).setTitle(item.label)
                    .setItems(labels, (d, index) -> choose(item.choices.get(index), thread, chat, changed, search))
                    .setNegativeButton("Cancel",null).create());
            return;
        }
        switch (item.action) {
            case AUDIO_CALL: call(thread, false); break;
            case VIDEO_CALL: call(thread, true); break;
            case SEARCH: search.run(); break;
            case MEDIA: sharedMedia(thread); break;
            case PINNED: pinnedMessages(thread); break;
            case KEYS:
                if (keys != null || MessengerSyncState.signingOut) break;
                keys = new CompareKeysScreen(activity, account, chat, palette, () -> keys = null);
                keys.show();
                break;
            case POLL: polls.create(thread); break;
            case MESSENGER: openMessenger(); break;
            case PERSON: openPerson(chat.peer, chat.shownName()); break;
            case THEME: customize(thread, changed); break;
            case DEVICE_EMOJI: chooseQuickEmoji(thread, changed); break;
            case DEVICE_MUTE:
                if (alerts.muted(thread)) {
                    alerts.mute(thread,0);
                    note("Message notifications are on");
                    changed.run();
                } else chooseMute(thread, changed);
                break;
            case BUBBLE: bubble(thread, chat.shownName()); break;
            case MARK_READ: markUnread(thread, false, chat); break;
            case MARK_UNREAD: markUnread(thread, true, chat); break;
            case PIN_CHAT: pinChat(thread, true, changed); break;
            case UNPIN_CHAT: pinChat(thread, false, changed); break;
            case DEVICE_MENTIONS:
                alerts.mentionsWhenMuted(thread, !Boolean.TRUE.equals(item.checked));
                changed.run();
                break;
            case DEVICE_RECEIPTS: setReceiptsOff(thread, Boolean.TRUE.equals(item.checked), changed); break;
            case NEW_GROUP:
                if (details != null) details.dismiss();
                manager.newGroup(opened -> { if (!disposed && openChat != null) openChat.accept(opened); },
                        chat.peer, chat.shownName());
                break;
            case MANAGE: manager.choose(item.option, thread, chat, changed); break;
            case DISAPPEARING: manager.disappearing(thread, changed); break;
            case COPY_LINK:
                if (InviteLink.copy(activity, chat.invite)) note(ChatDetails.COPIED);
                break;
            case SHARE_LINK:
                if (!InviteLink.share(activity, chat.invite)) note("No app can share this link");
                break;
            case QR_CODE: {
                android.widget.ImageView code = InviteLink.code(activity, chat.invite);
                if (code == null) note("This link is too long for a QR code");
                else show(new ChatQuestion(activity).setTitle(ChatDetails.QR).setView(code)
                        .setPositiveButton("Close", null).create());
                break;
            }
            default: break;
        }
    }

    /** The chat to float once Android allows it, and its name. */
    private String floating, floatingName;
    /** Android's page for all chats was opened for it, not that of this one. */
    private boolean floatsAny;

    private void bubble(String thread, String name) {
        if (!Bubbles.opens(activity, ShortcutSync.id(account, thread))) {
            if (Bubbles.selected(activity)) { select(thread, name); return; }
            note(Bubbles.settings(activity) ? "Turn on bubbles for Pigeon" : "Bubbles are off in Android settings");
            floating = thread;
            floatingName = name;
            floatsAny = true;
            return;
        }
        try {
            NativeInbox.execute(() -> {
                boolean floats = MessageNotifier.bubble(activity, account, thread, name);
                if (!floats) activity.runOnUiThread(() -> note("Could not open a bubble"));
            });
        } catch (RejectedExecutionException busy) { note("Could not open a bubble"); }
    }

    /** Only chosen chats may float: to the page where this one is chosen. */
    private void select(String thread, String name) {
        try {
            NativeInbox.execute(() -> {
                boolean known = ChatShortcuts.writable(inboxPath(), account, thread) && ChatShortcuts.ensure(activity, account, thread, name);
                activity.runOnUiThread(() -> {
                    if (disposed || MessengerSyncState.signingOut || activity.isFinishing()) return;
                    if (!known || !Bubbles.settings(activity, ShortcutSync.id(account, thread), name)) { note("Could not open a bubble"); return; }
                    note("Turn on the bubble for this chat");
                    floating = thread;
                    floatingName = name;
                    floatsAny = false;
                });
            });
        } catch (RejectedExecutionException busy) { note("Could not open a bubble"); }
    }

    /** The screen is back, perhaps from Android's page for bubbles. */
    void resumed() {
        String thread = floating;
        floating = null;
        if (thread == null || disposed || MessengerSyncState.signingOut) return;
        // Where only chosen chats may float now, this one still has to be chosen.
        if (Bubbles.opens(activity, ShortcutSync.id(account, thread)) || floatsAny && Bubbles.selected(activity)) bubble(thread, floatingName);
    }

    private void openMessenger() {
        Intent intent = MessageNotifier.official(activity);
        if (intent == null) note("Use Messenger on another device for calls");
        else try { activity.startActivity(intent); }
        catch (RuntimeException unavailable) { note("Could not open Messenger"); }
    }

    @Override public String quickEmoji(String thread) {
        if (thread == null) return NativeSendBar.LIKE;
        String local = shortcuts.getString(ChatMedia.avatarKey(thread), null);
        if (EmojiText.shortcut(local)) return local;
        long s = handle();
        if (s != 0) {
            try {
                String symbol = NativeWebSession.quickEmojiNative(s,thread);
                if (EmojiText.shortcut(symbol)) return symbol;
            } catch (RuntimeException | LinkageError unavailable) { }
        }
        return NativeSendBar.LIKE;
    }

    private void chooseQuickEmoji(String thread, Runnable refresh) {
        String key = ChatMedia.avatarKey(thread);
        show(new ChatQuestion(activity).setTitle("Quick reaction on this device only")
                .setMessage("Tap " + quickEmoji(thread) + " with an empty message box to send it as text. "
                        + "Your choice here changes this chat on this device only.")
                .setPositiveButton("Choose emoji", (d,i) -> pickEmoji(symbol -> {
                    if (disposed || MessengerSyncState.signingOut || !EmojiText.shortcut(symbol)) return;
                    shortcuts.edit().putString(key,symbol).apply();
                    refresh.run();
                }))
                .setNeutralButton("Use chat default", (d,i) -> {
                    if (disposed || MessengerSyncState.signingOut) return;
                    shortcuts.edit().remove(key).apply();
                    refresh.run();
                })
                .setNegativeButton("Cancel",null).create());
    }

    @Override public boolean muted(String thread) { return alerts.muted(thread); }

    private void chooseMute(String thread, Runnable refresh) {
        show(new ChatQuestion(activity).setTitle("Mute messages on this device only? Calls still ring.")
                .setItems(ChatAlerts.LABELS, (d,index) -> {
                    if (disposed || MessengerSyncState.signingOut) return;
                    alerts.mute(thread, ChatAlerts.DURATIONS[index]);
                    MessageNotifier.cancelMessages(activity, thread);
                    note("Message notifications muted");
                    refresh.run();
                }).setNegativeButton("Cancel",null).create());
    }

    /** The sheet of themes, from a long press on the ground of the chat or from its details. */
    @Override public void customize(String thread, Runnable refresh) {
        if (disposed || thread == null || MessengerSyncState.signingOut || themeSheet != null && themeSheet.showing()) return;
        manager.load(thread, chat -> {
            if (disposed || activity.isFinishing() || activity.isDestroyed() || themeSheet != null && themeSheet.showing()) return;
            boolean everyone = ChatManageFlow.options(chat).contains(ChatManageFlow.Option.THEME);
            themeSheet = new ThemeSheet(activity, palette, looks, thread, everyone, THEMES, COLORS, new ThemeSheet.Host() {
                @Override public boolean offer() { return manager.offers(); }
                @Override public void everyone(ChatTheme theme) { manager.theme(thread, theme.id, refresh); }
                @Override public void photo() {
                    themeThread = thread;
                    themeChanged = refresh;
                    pickOne(PICK_THEME);
                }
                @Override public void changed() { refresh.run(); }
            });
            themeSheet.show();
        });
    }

    /** One photo was picked for behind a chat: made ready, shown, and kept once it is taken. */
    private void photoBehind(Uri photo) {
        String thread = themeThread;
        Runnable refresh = themeChanged;
        themeThread = null;
        themeChanged = null;
        if (thread == null) return;
        files.execute(() -> {
            byte[] made = ChatPhoto.prepare(() -> {
                InputStream in = activity.getContentResolver().openInputStream(photo);
                if (in == null) throw new IOException();
                return in;
            });
            activity.runOnUiThread(() -> {
                if (disposed || activity.isFinishing() || activity.isDestroyed()) return;
                if (made == null) {
                    note("This photo can\u2019t be opened");
                    return;
                }
                if (themePreview != null) themePreview.dismiss();
                themePreview = new ThemePreview(activity, palette, looks, looks.withPhoto(thread), made, "your photo", ThemeSheet.HERE, () -> {
                    looks.wear(thread, made, kept -> {
                        if (kept) refresh.run();
                        else note("There\u2019s no room to keep this photo");
                    });
                    if (themeSheet != null) themeSheet.dismiss();
                    return true;
                });
                themePreview.show();
            });
        });
    }

    @Override public void styleComposer(TextView attach, TextView emojis, TextView mic, TextView send,
            boolean recording, boolean sendingText, boolean editing) {
        int size = dp(48);
        if (attach != null) ChatHeaderIcon.apply(attach, ChatHeaderIcon.Icon.ATTACH, size);
        if (emojis != null) ChatHeaderIcon.apply(emojis, ChatHeaderIcon.Icon.FACE, size);
        ChatHeaderIcon.apply(mic, ChatHeaderIcon.Icon.MIC, size);
        for (TextView key : new TextView[]{attach, emojis, mic, send}) if (key != null) PageMotion.gives(key);
        // The quick reaction and the arrow take each other's place.
        if (send.getBackground() instanceof ChatHeaderIcon != (sendingText && !editing)) PageMotion.pop(send);
        if (sendingText && !editing) ChatHeaderIcon.apply(send, ChatHeaderIcon.Icon.SEND, size);
        else {
            ChatHeaderIcon.clear(send);
            android.view.ViewGroup.LayoutParams params = send.getLayoutParams();
            int width = editing ? -2 : size;
            if (params.width != width || params.height != size) {
                params.width = width;
                params.height = size;
                send.setLayoutParams(params);
            }
            send.setPadding(editing ? dp(8) : 0,0,editing ? dp(8) : 0,0);
        }
    }

    @Override public void styleListHeader(TextView compose) {
        if (compose != null) ChatHeaderIcon.apply(compose, ChatHeaderIcon.Icon.COMPOSE, dp(48));
    }

    @Override public void styleHeader(TextView back, TextView find, TextView call, TextView video, TextView menu) {
        int size = dp(48);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, size);
        ChatHeaderIcon.apply(find, ChatHeaderIcon.Icon.FIND, size);
        ChatHeaderIcon.apply(call, ChatHeaderIcon.Icon.PHONE, size);
        ChatHeaderIcon.apply(video, ChatHeaderIcon.Icon.VIDEO, size);
        ChatHeaderIcon.apply(menu, ChatHeaderIcon.Icon.MORE, size);
    }

    @Override public void pickEmoji(java.util.function.Consumer<String> done) {
        show(EmojiPicker.build(activity, activity.getSharedPreferences(EmojiPicker.storeName(account), Context.MODE_PRIVATE),
                emoji -> { if (!disposed) done.accept(emoji); }));
    }

    @Override public Runnable leave(View screen, int from) {
        return PageMotion.leave(screen, palette.background, from);
    }

    @Override public void arrive(android.view.ViewGroup rows, boolean own) { PageMotion.arrive(rows, own); }

    @Override public void reorder(java.util.Map<View, Integer> rows) { PageMotion.reorder(rows); }
    @Override public void pop(View view) { PageMotion.pop(view); }
    @Override public void appear(View view) { PageMotion.appear(view); }
    @Override public void fadeOut(android.view.ViewGroup parent, View gone) { PageMotion.fadeOut(parent, gone); }

    @Override public void rise(View shade, View pill, View panel) { PageMotion.rise(shade, pill, panel); }

    @Override public void wear(ThemeLook look, boolean box) {
        int top = look == null ? palette.background : look.bar;
        int foot = look == null ? palette.background : box || look.background.length == 0 ? look.box
                : look.background[look.background.length - 1];
        boolean white = look == null ? palette.dark : NativeLook.inkNative(look.barInk) != Color.WHITE;
        if (top == statusColor && foot == footColor && white == statusWhite) return;
        statusWhite = white;
        statusColor = top;
        footColor = foot;
        if (!dimmed) colorBars();
    }

    /** The status bar changes its color along with the page under it, not ahead of it. */
    private void fadeStatus(int color) {
        android.view.Window window = activity.getWindow();
        if (statusFade != null) statusFade.cancel();
        statusFade = null;
        int from = window.getStatusBarColor();
        if (from == color) return;
        if (!PageMotion.allowed()) {
            window.setStatusBarColor(color);
            return;
        }
        statusFade = android.animation.ValueAnimator.ofArgb(from, color).setDuration(PageMotion.SHEET_MS);
        statusFade.addUpdateListener(at -> window.setStatusBarColor((Integer) at.getAnimatedValue()));
        statusFade.start();
    }

    private void colorBars() {
        android.view.Window window = activity.getWindow();
        fadeStatus(statusColor);
        window.setNavigationBarColor(footColor);
        FullScreen.statusIcons(window, statusWhite);
        FullScreen.footIcons(window, NativeLook.inkNative(footColor) == Color.WHITE);
    }

    @Override public void dim(boolean on) {
        dimmed = on;
        int color = on ? NativeLook.overNative(Color.BLACK, statusColor, 0x99) : palette.background;
        if (on) {
            fadeStatus(color);
            activity.getWindow().setNavigationBarColor(MessageOverlay.raised(palette));
            FullScreen.statusIcons(activity.getWindow(), true);
            FullScreen.footIcons(activity.getWindow(), palette.dark);
        } else colorBars();
        // Beside a camera cutout there is only the window's own background.
        activity.getWindow().getDecorView().setBackgroundColor(color);
        // The chat lies under a shade of its own, so it keeps its color while the window's is darker.
        android.view.ViewGroup screen = activity.findViewById(android.R.id.content);
        View root = screen == null ? null : screen.getChildAt(0);
        if (root == null) return;
        if (on) root.setBackgroundColor(palette.background);
        else root.setBackground(null);
    }

    @Override public void showReactions(NativeInbox.Message row) {
        if (row.unsent || row.reactions == null || disposed || MessengerSyncState.signingOut) return;
        if (activity.isFinishing() || activity.isDestroyed()) return;
        closeReactions();
        String path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
        // Reading works offline and with sending off; only the removal needs both.
        ReactionSheet list = new ReactionSheet(activity, palette, account, new ReactionSheet.Source() {
            public String[] counts() {
                return NativeInbox.locked(() -> NativeInbox.reactionCountsNative(
                        path, account, row.threadId, row.id), null, null);
            }
            public NativeInbox.Reaction[] people(String after, String emoji) {
                return NativeInbox.locked(() -> NativeInbox.reactionPeopleNative(
                        path, account, row.threadId, row.id, after, emoji), null, null);
            }
        }, NativeInbox::execute, task -> activity.runOnUiThread(() -> {
            if (!disposed && !MessengerSyncState.signingOut) task.run();
        }), (circle, sender) -> media.savedAvatar(circle, NativeInboxAdapter.PERSON + sender),
                unreact == null ? null : unreact.apply(row), this::closeReactions,
                () -> note("Couldn’t remove your reaction"));
        Dialog opened = AttachSheet.show(activity, palette, activity.getResources().getDisplayMetrics().density,
                list.view());
        FullScreen.underNavigation(opened.getWindow(), palette);
        opened.setOnDismissListener(d -> { if (reactions == opened) reactions = null; });
        reactions = opened;
        list.open();
    }

    @Override public void earlierTexts(NativeInbox.Message row) {
        if (row.unsent || disposed || MessengerSyncState.signingOut) return;
        closeHistory();
        historyRow = row;
        readHistory();
    }

    /**
     * Reads the earlier texts again. The list opens with the first answer and closes once they are not what
     * it shows: the message was unsent, removed or edited again.
     */
    private void readHistory() {
        NativeInbox.Message row = historyRow;
        if (row == null) return;
        String path = inboxPath();
        try {
            NativeInbox.execute(() -> {
                String[] found = NativeInbox.locked(() -> NativeInbox.earlierTextsNative(
                        path, account, row.threadId, row.id), null, null);
                activity.runOnUiThread(() -> showHistory(row, found));
            });
        } catch (RejectedExecutionException busy) { closeHistory(); }
    }

    private void showHistory(NativeInbox.Message row, String[] found) {
        if (historyRow != row || disposed || MessengerSyncState.signingOut
                || activity.isFinishing() || activity.isDestroyed()) return;
        String text = ReadableContent.history(found, at -> android.text.format.DateUtils.formatDateTime(activity, at,
                android.text.format.DateUtils.FORMAT_SHOW_DATE | android.text.format.DateUtils.FORMAT_SHOW_TIME));
        if (history != null) {
            if (!text.equals(historyText)) closeHistory();
            return;
        }
        if (text.isEmpty()) { historyRow = null; return; }
        historyText = text;
        AlertDialog opened = new ChatQuestion(activity).setTitle(ReadableContent.HISTORY).setMessage(text)
                .setPositiveButton("Close", null).create();
        opened.setOnDismissListener(d -> { if (history == opened) closeHistory(); });
        history = opened;
        opened.show();
    }

    private void closeHistory() {
        AlertDialog shown = history;
        history = null;
        historyRow = null;
        historyText = null;
        if (shown != null) shown.dismiss();
    }

    private void closeReactions() {
        if (reactions != null) reactions.dismiss();
        reactions = null;
    }

    @Override public void unreacts(java.util.function.Function<NativeInbox.Message,
            java.util.function.BooleanSupplier> remover) {
        unreact = remover;
    }

    @Override public void answers(java.util.function.Function<NativeInbox.Message, ViewerAnswer> made) {
        answers = made;
    }

    @Override public void pinMessage(NativeInbox.Message row, boolean pin) {
        if (!disposed && !MessengerSyncState.signingOut) manager.pin(row.threadId, row.id, pin);
    }

    @Override public void avatar(TextView view, String thread) { media.avatar(view, thread); }

    @Override public void mentionCandidates(String thread, java.util.function.Consumer<java.util.List<Mentions.Member>> ready) {
        if (disposed || thread == null || MessengerSyncState.signingOut) return;
        try {
            NativeInbox.execute(() -> {
                String path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
                java.util.List<Mentions.Member> found = NativeInbox.locked(() -> MentionMembers.of(
                        ChatManageFlow.Chat.parse(NativeChatManager.infoNative(path, account, thread)), account), null, null);
                activity.runOnUiThread(() -> {
                    if (!disposed && !MessengerSyncState.signingOut && found != null) ready.accept(found);
                });
            });
        } catch (RejectedExecutionException busy) { /* Nobody is offered. */ }
    }

    @Override public void chatHeading(String thread, java.util.function.Consumer<String> ready) {
        if (disposed || thread == null || MessengerSyncState.signingOut) return;
        try {
            NativeInbox.execute(() -> {
                String path = new File(activity.getNoBackupFilesDir(),"web-inbox-" + account + ".sqlite").getPath();
                String title = NativeInbox.locked(() -> NativeInbox.chatHeadingNative(path,account,thread), null, null);
                activity.runOnUiThread(() -> {
                    if (!disposed && !MessengerSyncState.signingOut) ready.accept(title);
                });
            });
        } catch (RejectedExecutionException busy) { /* Keep the current title. */ }
    }

    @Override public void chatHome(String thread, java.util.function.Consumer<String> moved) {
        if (disposed || MessengerSyncState.signingOut) return;
        try {
            NativeInbox.execute(() -> {
                String path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
                String home = NativeInbox.locked(() -> NativeInbox.chatHomeNative(path, account, thread), null, null);
                if (home != null) activity.runOnUiThread(() -> { if (!disposed && !MessengerSyncState.signingOut) moved.accept(home); });
            });
        } catch (RejectedExecutionException busy) { /* Asked again with the next news. */ }
    }

    @Override public void headerAvatar(TextView title, String thread) { media.headerAvatar(title, thread); }
    @Override public boolean retryPictures() { return media.retryPictures(); }
    @Override public void invalidateAvatars() { media.invalidateAvatars(); }

    // ---- voice messages -----------------------------------------------------------------------

    @Override public boolean playsVoice() { return true; }

    @Override public void voiceBubble(VoiceBubble view, NativeInbox.Message row, String said, String told) {
        sounding.bind(view, row, said, told);
    }

    @Override public boolean namesFiles() { return true; }

    @Override public MediaFacts.Fact fact(NativeInbox.Message row, Consumer<MediaFacts.Fact> later) {
        return facts.of(row, later);
    }

    @Override public void leftChat() {
        location.end();
        closeHistory();
        sounding.stop();
        media.forgetMotion();
        away.closed();
    }

    @Override public void sentPicture(String thread, String id, android.graphics.drawable.Drawable picture) {
        media.sent(thread, id, picture);
    }

    @Override public void placed() { media.place(); }

    @Override public void rest() { media.rest(); }

    @Override public void historyChanged() {
        sounding.changed();
        readHistory();
    }

    @Override public boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx, long stamp) {
        return media.preview(view, row, maxWidthPx, stamp);
    }

    @Override public void cardPicture(ImageView view, NativeInbox.Message row) { media.card(view, row); }
    @Override public void linkCard(String link, java.util.function.BooleanSupplier wanted,
            java.util.function.Consumer<LinkDraft.Card> done) {
        // The answer is only read on the main thread; a visit too many does no harm.
        java.util.concurrent.atomic.AtomicBoolean over = new java.util.concurrent.atomic.AtomicBoolean();
        NativeLinks.load(link, !media.sparing(), () -> !disposed && !over.get(), card -> activity.runOnUiThread(() -> {
            if (!disposed && wanted.getAsBoolean()) done.accept(card);
            else over.set(true);
        }));
    }
    @Override public boolean waitsForTap(ImageView view) { return media.waits(view); }
    @Override public void loadNow(NativeInbox.Message row) { media.loadNow(row); }
    @Override public boolean sparingData() { return media.sparing(); }

    static Bitmap sample(byte[] data, int edge) {
        BitmapFactory.Options o = new BitmapFactory.Options();
        o.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(data,0,data.length,o);
        if (o.outWidth <= 0 || o.outHeight <= 0 || o.outWidth > 32768 || o.outHeight > 32768) return null;
        o.inSampleSize = 1;
        while (Math.max(o.outWidth,o.outHeight)/o.inSampleSize > edge) o.inSampleSize *= 2;
        o.inJustDecodeBounds = false;
        return upright(BitmapFactory.decodeByteArray(data,0,data.length,o), MediaCleaner.turn(data));
    }

    /** As above, reading from a large file as the decoder goes. */
    static Bitmap sample(MediaData data, int edge) {
        BitmapFactory.Options o = new BitmapFactory.Options();
        o.inJustDecodeBounds = true;
        BitmapFactory.decodeStream(new BufferedInputStream(data.stream()), null, o);
        if (o.outWidth <= 0 || o.outHeight <= 0 || o.outWidth > 32768 || o.outHeight > 32768) return null;
        o.inSampleSize = 1;
        while (Math.max(o.outWidth,o.outHeight)/o.inSampleSize > edge) o.inSampleSize *= 2;
        o.inJustDecodeBounds = false;
        // The turn is stated in the header.
        byte[] header = data.head(256 * 1024);
        return upright(BitmapFactory.decodeStream(new BufferedInputStream(data.stream()), null, o),
                MediaCleaner.turn(header));
    }

    /** {@code stored}, or a copy turned as its file asks. This decoder does not do that itself. */
    private static Bitmap upright(Bitmap stored, int turn) {
        if (stored == null || turn <= 1) return stored;
        Matrix matrix = new Matrix();
        if (turn == 3 || turn == 4) matrix.setRotate(180);
        else if (turn == 5 || turn == 6) matrix.setRotate(90);
        else if (turn >= 7) matrix.setRotate(270);
        if (turn == 2 || turn == 4 || turn == 5 || turn == 7) matrix.postScale(-1, 1);
        Bitmap made = Bitmap.createBitmap(stored, 0, 0, stored.getWidth(), stored.getHeight(), matrix, true);
        if (made != stored) stored.recycle();
        return made;
    }

    @Override public void pick(String thread, NativeSendBar bar) {
        final long opened = bar.generation();
        if (!bar.acceptsFile(thread, opened)) return;
        attachSheet(thread, bar, opened, AttachChoices.of(bar.encrypted(),
                CameraCapture.available(activity, false), CameraCapture.available(activity, true)));
    }

    @Override public void take(String thread, NativeSendBar bar, boolean gallery) {
        long opened = bar.generation();
        if (bar.acceptsFile(thread, opened))
            attach(thread, bar, opened, gallery ? AttachChoices.Kind.PHOTOS : AttachChoices.Kind.CAMERA);
    }

    @Override public void styleTools(TextView camera, TextView gallery) {
        ChatHeaderIcon.apply(camera, ChatHeaderIcon.Icon.CAMERA, dp(48));
        ChatHeaderIcon.apply(gallery, ChatHeaderIcon.Icon.PHOTOS, dp(48));
    }

    /** A sheet for one chat and composer generation. A choice made after either changed does nothing. */
    private void attachSheet(String thread, NativeSendBar bar, long opened, List<AttachChoices.Choice> choices) {
        closeSheet();
        if (disposed || activity.isFinishing() || activity.isDestroyed()) return;
        Palette colors = palette();
        float density = activity.getResources().getDisplayMetrics().density;
        android.widget.LinearLayout content = AttachSheet.content(activity, colors, density,
                AttachChoices.heading(bar.encrypted()), choices,
                kind -> ChatHeaderIcon.drawable(attachIcon(kind), colors.link),
                kind -> {
                    closeSheet();
                    if (bar.acceptsFile(thread, opened)) attach(thread, bar, opened, kind);
                });
        // Recent photos go above the rows of the first sheet, not above the two camera choices.
        for (AttachChoices.Choice choice : choices)
            if (choice.kind == AttachChoices.Kind.PHOTOS) recent = RecentMedia.add(activity, colors, content, (chosen, small, look) -> {
                closeSheet();
                targetMedia = true;
                List<MediaSends.Item> items = items(chosen, false);
                if (look) {
                    hold(items, thread);
                    open(thread, items.get(0));
                } else if (MediaSends.of(activity).send(bar, thread, items, "", small) == null) note(NOT_NOW);
            });
        sheet = AttachSheet.show(activity, colors, density, content);
        if (recent != null) recent.shownIn(sheet);
        FullScreen.underNavigation(sheet.getWindow(), colors);
    }

    private void closeSheet() {
        if (recent != null) recent.close();
        recent = null;
        if (sheet != null) sheet.dismiss();
        sheet = null;
    }

    private static ChatHeaderIcon.Icon attachIcon(AttachChoices.Kind kind) {
        switch (kind) {
            case CAMERA: case TAKE_PHOTO: return ChatHeaderIcon.Icon.CAMERA;
            case RECORD_VIDEO: return ChatHeaderIcon.Icon.VIDEO;
            case PHOTOS: return ChatHeaderIcon.Icon.PHOTOS;
            case FILES: return ChatHeaderIcon.Icon.FILE;
            case CONTACT: return ChatHeaderIcon.Icon.PERSON;
            case LOCATION: return ChatHeaderIcon.Icon.PIN;
            default: return ChatHeaderIcon.Icon.STICKER;
        }
    }

    private void attach(String thread, NativeSendBar bar, long opened, AttachChoices.Kind kind) {
        targetGeneration = opened;
        switch (kind) {
            case STICKERS:
                bar.showStickers();
                return;
            case CONTACT:
                manager.shareContact(thread);
                return;
            case LOCATION:
                location.start(thread, bar);
                return;
            case CAMERA:
                boolean photo = CameraCapture.available(activity, false), video = CameraCapture.available(activity, true);
                if (photo && video) attachSheet(thread, bar, opened, AttachChoices.camera(bar.encrypted(), true, true));
                else camera(thread, bar, video);
                return;
            case TAKE_PHOTO:
            case RECORD_VIDEO:
                camera(thread, bar, kind == AttachChoices.Kind.RECORD_VIDEO);
                return;
            default:
                targetThread = thread;
                target = bar;
                asSticker = kind == AttachChoices.Kind.STICKER_FILE;
                targetMedia = kind == AttachChoices.Kind.PHOTOS;
                fromPhotos = kind == AttachChoices.Kind.PHOTOS && photoPicker();
                if (fromPhotos) return;
                Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                        .setType(AttachChoices.pickerType(kind));
                if (AttachChoices.multiple(kind)) pick.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                String[] types = AttachChoices.pickerTypes(kind);
                if (types != null) pick.putExtra(Intent.EXTRA_MIME_TYPES, types);
                try { activity.startActivityForResult(pick, PICK); }
                catch (RuntimeException unavailable) { target = null; note("No file picker available"); }
        }
    }

    private void pickStory() { pickOne(PICK_STORY); }

    /** One photo, from Android's photo picker or else its file picker. */
    private void pickOne(int request) {
        int extension = Build.VERSION.SDK_INT >= 30
                ? android.os.ext.SdkExtensions.getExtensionVersion(Build.VERSION_CODES.R) : 0;
        try {
            activity.startActivityForResult(AttachChoices.photoPicker(Build.VERSION.SDK_INT, extension)
                    ? new Intent(android.provider.MediaStore.ACTION_PICK_IMAGES).setType("image/*")
                    : new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("image/*"), request);
        } catch (RuntimeException unavailable) {
            note("No file picker available");
        }
    }

    /** Opens Android's photo picker where there is one. False leaves the choice to the file picker. */
    private boolean photoPicker() {
        int extension = Build.VERSION.SDK_INT >= 30
                ? android.os.ext.SdkExtensions.getExtensionVersion(Build.VERSION_CODES.R) : 0;
        if (!AttachChoices.photoPicker(Build.VERSION.SDK_INT, extension)) return false;
        try {
            activity.startActivityForResult(new Intent(android.provider.MediaStore.ACTION_PICK_IMAGES)
                    .putExtra(android.provider.MediaStore.EXTRA_PICK_IMAGES_MAX, AttachChoices.MOST), PICK);
            return true;
        } catch (RuntimeException unavailable) {
            return false;
        }
    }

    /**
     * Hands one cache file to the camera app to write into, then treats what it wrote as a picked file.
     */
    private void camera(String thread, NativeSendBar bar, boolean video) {
        if (!CameraCapture.available(activity, video)) { note("No camera app is available"); return; }
        // Calls use the camera itself, and Android then lends no camera app without this either.
        if (activity.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            long opened = bar.generation();
            cameraAllowed = () -> { if (bar.acceptsFile(thread, opened)) camera(thread, bar, video); };
            try { activity.requestPermissions(new String[]{Manifest.permission.CAMERA}, CAMERA_REQUEST); }
            catch (RuntimeException unavailable) { cameraAllowed = null; }
            return;
        }
        Uri output = CaptureProvider.uri(video);
        // A stale file from an earlier capture must not be sent by accident.
        CaptureProvider.discard(activity, output);
        targetThread = thread;
        target = bar;
        asSticker = false;
        pendingCapture = output;
        try { activity.startActivityForResult(CameraCapture.captureIntent(video, output, bar.encrypted()), CAPTURE); }
        catch (RuntimeException unavailable) { finishCapture(output); pendingCapture = null; target = null; note("No camera app is available"); }
    }

    private void revokeCapture(Uri output) {
        try { activity.revokeUriPermission(output, Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_READ_URI_PERMISSION); }
        catch (RuntimeException ignored) {}
    }

    private void finishCapture(Uri output) {
        revokeCapture(output);
        CaptureProvider.discard(activity, output);
    }

    // ---- Voice notes ---------------------------------------------------

    /** The mic was tapped: start a recording once the microphone is allowed. */
    @Override public void voice(String thread, NativeSendBar bar) {
        if (disposed) return;
        if (recorder != null || recorded != null) return;
        if (pendingVoiceBar != null) return; // a permission ask is already on screen
        long opened = bar.generation();
        if (thread == null || !bar.acceptsFile(thread, opened)) return;
        if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            pendingVoiceGeneration = opened;
            pendingVoiceBar = bar;
            pendingVoiceThread = thread;
            try { activity.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, VOICE_REQUEST); }
            catch (RuntimeException unavailable) { pendingVoiceBar = null; pendingVoiceThread = null; }
            return;
        }
        startRecording(bar, thread, opened);
    }

    /**
     * The microphone is held. Without the permission this only asks for it: the finger is gone by the time the
     * answer comes, so the answer starts nothing.
     */
    @Override public boolean voiceHold(String thread, NativeSendBar bar) {
        if (disposed || recorder != null || recorded != null || pendingVoiceBar != null || !activity.hasWindowFocus()) return false;
        long opened = bar.generation();
        if (thread == null || !bar.acceptsFile(thread, opened)) return false;
        if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            try { activity.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, VOICE_REQUEST); }
            catch (RuntimeException unavailable) { /* Asked again at the next press. */ }
            return false;
        }
        startRecording(bar, thread, opened);
        return recorder != null;
    }

    private boolean takeFocus() {
        AudioFocusRequest wanted = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE)
                .setOnAudioFocusChangeListener(change -> {
                    // A call takes the sound. A passing notification that only asks to duck does not.
                    if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) voiceStop();
                }, voiceTick).build();
        AudioManager sound = (AudioManager) activity.getSystemService(Context.AUDIO_SERVICE);
        if (sound == null || sound.requestAudioFocus(wanted) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return false;
        focus = wanted;
        return true;
    }

    private void leaveFocus() {
        AudioManager sound = focus == null ? null : (AudioManager) activity.getSystemService(Context.AUDIO_SERVICE);
        if (sound != null) sound.abandonAudioFocusRequest(focus);
        focus = null;
    }

    /** The cancel control was tapped: drop the recording without sending. */
    @Override public void voiceDiscard() { discardVoiceNote(); }

    /** The activity forwards the answer to the gallery question of the attach sheet. */
    void galleryPermissionResult(int[] results) {
        if (recent != null) recent.answered(results);
    }

    /** The activity forwards the microphone permission result; it only ever starts the pending recording. */
    void cameraPermissionResult(int[] results) {
        Runnable then = cameraAllowed;
        cameraAllowed = null;
        if (disposed || then == null || results == null || results.length == 0) return;
        if (results[0] == PackageManager.PERMISSION_GRANTED) then.run(); else note("Allow the camera to take a photo or video");
    }

    void voicePermissionResult(int[] results) {
        NativeSendBar bar = pendingVoiceBar;
        String thread = pendingVoiceThread;
        pendingVoiceBar = null;
        pendingVoiceThread = null;
        if (disposed) return;
        boolean granted = results != null && results.length > 0
                && results[0] == PackageManager.PERMISSION_GRANTED;
        if (!granted) { note("Microphone permission is needed for a voice note"); return; }
        // Null when the ask came from a held microphone.
        if (bar == null) return;
        startRecording(bar, thread, pendingVoiceGeneration);
    }

    private void startRecording(NativeSendBar bar, String thread, long opened) {
        sounding.pause();
        if (disposed || recorder != null || recorded != null || !bar.acceptsFile(thread, opened)) return;
        VoiceRecorder rec = new VoiceRecorder(activity);
        if (!takeFocus() || !rec.start()) {
            leaveFocus();
            note("Could not start recording");
            return;
        }
        recorder = rec;
        voiceGeneration = opened;
        voiceBar = bar;
        voiceThread = thread;
        bar.voiceState(true);
        bar.voiceHeard(0, VoiceRecorder.elapsed(0));
        voiceTick.removeCallbacks(voiceTicker);
        voiceTick.post(voiceTicker);
    }

    /** Ends the recording and keeps it. False when there is nothing to keep, which was said. */
    private boolean endRecording() {
        voiceTick.removeCallbacks(voiceTicker);
        leaveFocus();
        VoiceRecorder rec = recorder;
        recorder = null;
        long millis = rec.elapsed();
        byte[] shape = rec.shape(millis);
        File file = rec.file();
        if (rec.stop() && file != null && file.isFile() && file.length() > 0) {
            recorded = new Recorded(file, millis, shape);
            return true;
        }
        if (file != null) file.delete();
        discardVoiceNote();
        note("Nothing was recorded");
        return false;
    }

    @Override public void voiceStop() { if (recorder != null && endRecording()) showRecorded(); }

    private void showRecorded() {
        // Its first four bytes are its length.
        byte[] heights = recorded.shape.length > 4 ? Arrays.copyOfRange(recorded.shape, 4, recorded.shape.length) : null;
        if (voiceBar != null) voiceBar.voiceReview(heights, VoiceRecorder.elapsed(recorded.millis));
    }

    @Override public void voicePlay() {
        if (recorded == null || recorded.leaving || disposed) return;
        if (listening != null) {
            stopListening();
            return;
        }
        sounding.pause();
        android.media.MediaPlayer player = new android.media.MediaPlayer();
        try {
            player.setDataSource(recorded.file.getAbsolutePath());
            player.setOnCompletionListener(done -> stopListening());
            player.setOnErrorListener((failed, what, extra) -> { stopListening(); return true; });
            player.prepare();
            player.start();
        } catch (java.io.IOException | RuntimeException unplayable) {
            player.release();
            note("Couldn’t play the recording. Try again.");
            return;
        }
        listening = player;
        listener.run();
    }

    /** Back to its start: a voice message is short. */
    private void stopListening() {
        voiceTick.removeCallbacks(listener);
        if (listening == null) return;
        listening.release();
        listening = null;
        if (recorded != null && voiceBar != null) voiceBar.voicePlays(false, 0, VoiceRecorder.elapsed(recorded.millis));
    }

    /** Ends the recording if it runs, reads it off the main thread and sends it. What cannot be sent stays to try again. */
    @Override public void voiceSend() {
        if (recorder != null && !endRecording()) return;
        Recorded note = recorded;
        NativeSendBar bar = voiceBar;
        if (note == null || note.leaving || bar == null) return;
        stopListening();
        note.leaving = true;
        String thread = voiceThread;
        long opened = voiceGeneration;
        files.execute(() -> {
            byte[] bytes = null;
            try (InputStream in = new FileInputStream(note.file)) { bytes = AttachmentInput.read(in, note.file.length()); }
            catch (Exception failed) { /* Said below. */ }
            byte[] data = bytes;
            activity.runOnUiThread(() -> {
                boolean sent = false;
                // Deleted or left meanwhile: it is not sent.
                if (recorded == note && !disposed && data != null && data.length > 0 && bar.generation() == opened) {
                    boolean opus = VoiceRecorder.opusForSdk(Build.VERSION.SDK_INT);
                    // The composer takes nothing while it is busy with this.
                    bar.voiceState(false);
                    sent = MediaSends.of(activity).send(bar, thread, new NativeSendFlow.File(VoiceRecorder.recordingName(opus),
                            VoiceRecorder.mimeForSdk(Build.VERSION.SDK_INT), data, false, false, true, 0, 0, note.shape));
                    if (!sent) bar.voiceState(true);
                }
                if (data != null) Arrays.fill(data, (byte) 0);
                if (recorded != note) return;
                note.leaving = false;
                if (sent) discardVoiceNote();
                else {
                    showRecorded();
                    note("Couldn’t send the voice message. Try again.");
                }
            });
        });
    }

    /** Drops the recording in progress or waiting, keeping no file. */
    private void discardVoiceNote() {
        voiceTick.removeCallbacks(voiceTicker);
        leaveFocus();
        stopListening();
        VoiceRecorder rec = recorder;
        Recorded note = recorded;
        NativeSendBar bar = voiceBar;
        recorder = null;
        recorded = null;
        voiceBar = null;
        voiceThread = null;
        if (rec != null) rec.discard();
        if (note != null) note.file.delete();
        if (bar != null) bar.voiceState(false);
    }

    private void closeTray() {
        if (tray != null) tray.close();
        tray = null;
    }

    private void closeStickers() {
        closeTray();
        if (shelf != null) shelf.close();
        shelf = null;
    }

    private void closeMediaSearch() {
        if (mediaSearch != null) mediaSearch.dismiss();
        mediaSearch = null;
    }

    /**
     * The panel's search key: emoji, and where they can be sent also stickers and GIFs. Looking needs no
     * permission to send.
     */
    @Override public void search(String thread, NativeSendBar bar, long generation, Consumer<String> done) {
        if (disposed) return;
        closeMediaSearch();
        boolean media = bar.offersStickers(thread, generation);
        StickerShelf stickers = new StickerShelf(activity, palette, shelfHost(thread, bar, generation));
        GifShelf gifs = new GifShelf(activity, palette, gifHost(thread, bar, generation));
        SharedPreferences used = activity.getSharedPreferences(EmojiPicker.storeName(account), Context.MODE_PRIVATE);
        Dialog window = MediaSearch.build(activity, palette, EmojiGlyphs.only(EmojiText.recents(used.getString(EmojiPicker.KEY, ""))),
                media ? stickers::row : null, media ? gifs::row : null, emoji -> {
                    if (disposed || MessengerSyncState.signingOut) return;
                    used.edit().putString(EmojiPicker.KEY,
                            EmojiText.pushRecent(used.getString(EmojiPicker.KEY, ""), emoji)).apply();
                    closeMediaSearch();
                    done.accept(emoji);
                }, () -> {
                    stickers.close();
                    gifs.close();
                });
        mediaSearch = window;
        FullScreen.show(window);
    }

    /** What the pack and search shelves send into: the chat that was open when they were opened. */
    private StickerShelf.Host shelfHost(String thread, NativeSendBar bar, long generation) {
        return new StickerShelf.Host() {
            public long handle() { return WebChatTools.this.handle(); }
            public void chosen(long sticker, android.graphics.drawable.Drawable still) {
                if (firstTap()) sendListed(thread, bar, generation, sticker, still);
            }
        };
    }

    private long tappedAt;

    /** A tap on a sticker or a GIF sends it at once, as in Messenger, so the second of a double tap is dropped. */
    private boolean firstTap() {
        long now = android.os.SystemClock.uptimeMillis();
        if (now - tappedAt < 500) return false;
        tappedAt = now;
        return true;
    }

    private void sendListed(String thread, NativeSendBar bar, long opened, long sticker,
            android.graphics.drawable.Drawable still) {
        if (disposed || !bar.acceptsFile(thread, opened)) {
            if (!disposed) note(bar.offersStickers(thread, opened)
                    ? "Wait for the last send to finish" : "That sticker can\u2019t be sent here now");
            return;
        }
        if (bar.encrypted()) {
            readListedSticker(thread, bar, opened, sticker);
            return;
        }
        if (bar.sendListedSticker(thread, opened, sticker)) {
            bar.showSent(still);
            closeMediaSearch();
        } else note("Sticker was not queued");
    }

    /** An encrypted chat takes no sticker by its number: its picture is fetched and goes out sealed, as one of one's own does. */
    private void readListedSticker(String thread, NativeSendBar bar, long opened, long sticker) {
        long session = handle();
        if (session == 0) { note("Reconnect to use stickers"); return; }
        try {
            NativeInbox.execute(() -> {
                StickerTray.Selection read = null;
                try {
                    StickerFiles files = new StickerFiles(activity.getCacheDir());
                    byte[] file = StickerShelf.file(files, session, sticker, true);
                    if (file == null || !StickerTray.isWebp(file)) file = StickerShelf.file(files, session, sticker, false);
                    read = StickerTray.listed(activity.getResources(), file);
                }
                catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) { /* Said below. */ }
                StickerTray.Selection ready = read;
                activity.runOnUiThread(() -> {
                    if (disposed || activity.isFinishing() || activity.isDestroyed() || !bar.encrypted()) {
                        if (ready != null) ready.clear();
                    } else if (ready == null) note("That sticker is not available");
                    else sendSticker(thread, bar, opened, null, null, ready);
                });
            });
        } catch (RejectedExecutionException busy) { note("Try again in a moment"); }
    }

    /** Fills the panel's GIF tab. Returns what stops the loading and drops the previews. */
    private Runnable gifs(String thread, NativeSendBar bar, long generation, LinearLayout into) {
        GifShelf opened = new GifShelf(activity, palette, gifHost(thread, bar, generation));
        opened.page(into);
        return opened::close;
    }

    private GifShelf.Host gifHost(String thread, NativeSendBar bar, long generation) {
        return new GifShelf.Host() {
            public long handle() { return WebChatTools.this.handle(); }
            public void chosen(long gif) { if (firstTap()) sendGif(thread, bar, generation, gif); }
        };
    }

    /**
     * Downloads the chosen GIF on the files worker and sends it through the route a picked photo or video takes:
     * an encrypted chat gets a video that plays as a GIF (a GIF is converted first), a plain one the GIF as it is.
     * The chat is checked again where the file is handed over.
     */
    private void sendGif(String thread, NativeSendBar bar, long opened, long gif) {
        long session = handle();
        boolean encrypted = bar.encrypted();
        if (disposed) return;
        if (session == 0 || !bar.acceptsFile(thread, opened)) {
            note(session == 0 ? "Reconnect to send GIFs" : bar.offersStickers(thread, opened)
                    ? "Wait for the last send to finish" : "That GIF can\u2019t be sent here now");
            return;
        }
        note("Getting the GIF\u2026");
        try {
            files.execute(() -> {
                GifPicker.Prepared made = GifPicker.prepare(encrypted,
                        preferVideo -> NativeCatalog.gifFileNative(session, gif, preferVideo),
                        (raw, mime, name, encrypting) -> {
                            if (encrypting && "image/gif".equals(mime)) activity.runOnUiThread(() -> note("Converting GIF\u2026"));
                            return MediaForms.encode(activity, raw, name, mime, encrypting, false, true).file;
                        });
                activity.runOnUiThread(() -> {
                    // The composer checks the chat and the session again where the file is handed over.
                    GifPicker.Outcome outcome = GifPicker.submit(made, file -> !disposed && bar.sendFile(thread, opened, file));
                    android.util.Log.i(GifPicker.LOG_TAG, GifPicker.sendLine(encrypted, outcome));
                    if (outcome == GifPicker.Outcome.QUEUED) closeMediaSearch();
                    else if (!disposed) note("GIF was not sent");
                });
            });
        } catch (RejectedExecutionException closing) { note("GIF was not sent"); }
    }

    /**
     * Fills the panel's sticker tab: the chosen part over the strip of keys. Returns what cancels the loading and
     * drops the pictures.
     */
    private Runnable stickers(String thread, NativeSendBar bar, long generation, LinearLayout into) {
        closeStickers();
        LinearLayout page = new LinearLayout(activity);
        page.setOrientation(LinearLayout.VERTICAL);
        // Own stickers are read again each time, into the same place.
        Runnable[] leave = {() -> {}};
        Consumer<Boolean> own = favoritesOnly -> {
            leave[0].run();
            closeTray();
            page.removeAllViews();
            if (disposed || !bar.offersStickers(thread, generation)) return;
            boolean[] gone = {false};
            leave[0] = () -> gone[0] = true;
            ownStickers(thread, bar, generation, page, gone, favoritesOnly);
        };
        StickerShelf opened = new StickerShelf(activity, palette, shelfHost(thread, bar, generation));
        shelf = opened;
        into.addView(page, new LinearLayout.LayoutParams(-1, 0, 1));
        into.addView(opened.strip(page, () -> own.accept(false), () -> own.accept(true), () -> {
            leave[0].run();
            closeTray();
        }), new LinearLayout.LayoutParams(-1, dp(48)));
        own.accept(false);
        return () -> {
            leave[0].run();
            closeStickers();
        };
    }

    private void ownStickers(String thread, NativeSendBar bar, long generation, LinearLayout into,
            boolean[] gone, boolean favoritesOnly) {
        TextView status = new TextView(activity);
        status.setGravity(Gravity.CENTER);
        status.setTextColor(palette().muted);
        status.setPadding(dp(16), dp(12), dp(16), dp(12));
        into.addView(status, new LinearLayout.LayoutParams(-1, -2));
        final boolean plain = !bar.encrypted();
        long session = source.session();
        if (session == 0) { status.setText("Reconnect to use stickers"); return; }
        String[] references = favorites.references();
        try {
            NativeInbox.execute(() -> {
                String path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
                StickerRecents.Entry[] refs = NativeInbox.locked(
                        () -> NativeInbox.stickerRefsNative(path, account, plain, references), null, null);
                java.util.Map<StickerRecents.Entry,Long> eligible = new java.util.LinkedHashMap<>();
                if (refs != null) {
                    for (StickerRecents.Entry entry : refs) {
                        if (disposed || session != source.session()) break;
                        // Unencrypted destinations accept catalog IDs only. The
                        // gateway revalidates the exact source before submission.
                        if (plain && entry.encrypted) continue;
                        long id = entry.encrypted ? 0 : source.catalog(session,entry);
                        if (!plain || id > 0) eligible.put(entry,plain ? id : null);
                    }
                }
                activity.runOnUiThread(() -> {
                    // The status line leaves its place when another part of the tab was chosen meanwhile.
                    if (gone[0] || disposed || session != source.session() || !bar.offersStickers(thread,generation)
                            || status.getParent() != into) return;
                    if (refs == null) { status.setText("Couldn’t load stickers"); return; }
                    into.removeAllViews();
                    showStickers(thread, bar, generation, session, eligible, into, favoritesOnly);
                });
            });
        } catch (RejectedExecutionException busy) { status.setText("Couldn’t load stickers"); }
    }

    private void showStickers(String thread, NativeSendBar bar, long generation, long session,
            java.util.Map<StickerRecents.Entry,Long> eligible, LinearLayout into, boolean favoritesOnly) {
        boolean catalog = !bar.encrypted();
        StickerTray opened = new StickerTray(activity, palette, new StickerTray.Host() {
            public long handle() { return !disposed && session == source.session() ? session : 0; }
            public void note(String text) { WebChatTools.this.note(text); }
            public boolean catalogOnly() { return catalog; }
            public boolean sparing() { return stickerSaver.sparing(); }
            public byte[] read(long expected, StickerRecents.Entry entry) {
                if (expected != handle() || catalog && (entry.encrypted || !eligible.containsKey(entry))) return null;
                return source.sticker(expected, entry);
            }
            public void picked(StickerRecents.Entry entry, StickerTray.Selection selection) {
                if (!firstTap()) selection.clear();
                else sendSticker(thread, bar, generation, entry, eligible.get(entry), selection);
            }
        });
        tray = opened;
        into.addView(opened.content(eligible, favorites, favoritesOnly), new LinearLayout.LayoutParams(-1, -1));
    }

    @Override public ComposerPanel.Host panelHost() {
        return new ComposerPanel.Host() {
            private final SharedPreferences sizes = activity.getSharedPreferences("composer-panel", Context.MODE_PRIVATE);

            private SharedPreferences used() {
                return activity.getSharedPreferences(EmojiPicker.storeName(account), Context.MODE_PRIVATE);
            }
            @Override public int keyboard(View anchor) { return ComposerKeyboard.height(anchor); }
            @Override public void watch(View anchor, Runnable changed) { ComposerKeyboard.watch(anchor, changed); }
            @Override public int screenHeight() { return activity.getResources().getDisplayMetrics().heightPixels; }
            @Override public boolean landscape() {
                return activity.getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
            }
            @Override public boolean hardwareKeyboard() {
                Configuration now = activity.getResources().getConfiguration();
                return now.keyboard != Configuration.KEYBOARD_NOKEYS
                        && now.hardKeyboardHidden != Configuration.HARDKEYBOARDHIDDEN_YES;
            }
            @Override public int remembered(boolean landscape) {
                return sizes.getInt(landscape ? "keyboard-landscape" : "keyboard-portrait", 0);
            }
            @Override public void remember(boolean landscape, int px) {
                sizes.edit().putInt(landscape ? "keyboard-landscape" : "keyboard-portrait", px).apply();
            }
            @Override public List<String> recents() {
                return EmojiText.recents(used().getString(EmojiPicker.KEY, ""));
            }
            @Override public void used(String emoji) {
                if (disposed || MessengerSyncState.signingOut) return;
                SharedPreferences store = used();
                store.edit().putString(EmojiPicker.KEY,
                        EmojiText.pushRecent(store.getString(EmojiPicker.KEY, ""), emoji)).apply();
            }
            @Override public void tones(View cell, String[] choices, Consumer<String> chosen) {
                TonePopup.show(activity, cell, choices, palette, chosen);
            }
            @Override public void press(View key) { PressMark.round(key, palette); }
            @Override public void appear(View page) { PageMotion.appear(page); }
            @Override public Runnable media(ComposerPanelState.Tab tab, String thread, NativeSendBar bar, long generation,
                    LinearLayout into) {
                return tab == ComposerPanelState.Tab.GIFS ? gifs(thread, bar, generation, into)
                        : stickers(thread, bar, generation, into);
            }
        };
    }

    @Override public void styleFold(TextView arrow) {
        ChatHeaderIcon.apply(arrow, ChatHeaderIcon.Icon.CHEVRON, dp(48));
    }

    @Override public void styleKeyboardKey(TextView key) {
        ChatHeaderIcon.apply(key, ChatHeaderIcon.Icon.KEYBOARD, dp(48));
    }

    private void sendSticker(String thread, NativeSendBar bar, long opened, StickerRecents.Entry entry,
            Long catalog, StickerTray.Selection selection) {
        if (disposed || !bar.acceptsFile(thread, opened) || (!bar.encrypted() && catalog == null)) {
            selection.clear();
            if (!disposed && bar.offersStickers(thread, opened) && !bar.acceptsFile(thread, opened))
                note("Wait for the last send to finish");
            return;
        }
        NativeSendFlow.File file = new NativeSendFlow.File("sticker.webp","image/webp",selection.data,true,
                selection.width,selection.height,new byte[0]);
        boolean accepted = catalog != null ? bar.sendSticker(thread, opened, entry.thread, entry.id, catalog)
                : bar.sendFile(thread, opened, file);
        selection.clear();
        if (accepted) {
            bar.showSent(selection.preview);
            closeMediaSearch();
        } else note("Sticker was not queued");
    }

    @Override public boolean pasted(String thread, NativeSendBar bar, List<Uri> from, boolean pictures,
            Runnable release) {
        if (disposed || from.isEmpty()) return false;
        long opened = bar.generation();
        String refusal = !bar.acceptsFile(thread, opened)
                ? pictures ? "A picture can\u2019t be sent right now" : "A file can\u2019t be sent right now"
                : from.size() > AttachChoices.MOST ? "Choose up to " + AttachChoices.MOST + " files at a time." : null;
        String unread = pictures ? "This picture can\u2019t be read here" : "This file can\u2019t be read here";
        ShareOut.Live copied = SharedFileProvider.copied(activity, from.get(0));
        // Another app named these, so this app's own files are refused as in a share, except the one copied here.
        if (copied == null) for (Uri uri : from) if (refusal == null && !readable(uri)) refusal = unread;
        if (refusal != null) { note(refusal); return false; }
        if (copied != null) {
            Context app = activity.getApplicationContext();
            try {
                files.execute(() -> {
                    MediaSends.Item item = null;
                    try { item = MediaSends.pasted(app, copied); }
                    catch (IOException | RuntimeException gone) { /* Told below. */ }
                    MediaSends.Item ready = item;
                    activity.runOnUiThread(() -> {
                        release.run();
                        if (ready == null) note(unread);
                        else if (disposed || MessengerSyncState.signingOut) ready.close();
                        else hold(new ArrayList<>(java.util.Collections.singletonList(ready)), thread);
                    });
                });
            } catch (RejectedExecutionException closing) { return false; }
            return true;
        }
        List<MediaSends.Item> items = new ArrayList<>(from.size());
        int[] left = {from.size()};
        for (Uri uri : from) {
            MediaSends.Item item = new MediaSends.Item(uri);
            item.picture = pictures;
            item.release = () -> { if (--left[0] == 0) release.run(); };
            items.add(item);
        }
        hold(items, thread);
        return true;
    }

    boolean result(int request, int code, Intent intent) {
        final long opened = targetGeneration;
        if (request == CAPTURE) {
            // The camera writes to the file we named; its result carries no URI, so use the one we set.
            final Uri capture = pendingCapture;
            if (capture != null) revokeCapture(capture);
            pendingCapture = null;
            final NativeSendBar bar = target;
            target = null;
            final String thread = targetThread;
            if (capture == null || bar == null || code != Activity.RESULT_OK) {
                if (capture != null) CaptureProvider.discard(activity, capture);
                return true;
            }
            // It gets a name of its own, and goes once it was sent or let go of.
            MediaSends.Item taken = MediaSends.taken(activity, capture);
            CaptureProvider.discard(activity, capture);
            if (taken != null) hold(new ArrayList<>(java.util.Collections.singletonList(taken)), thread);
            else note("The camera saved nothing");
            return true;
        }
        if (request == ChatManager.PICK_PHOTO) {
            manager.photoPicked(code, intent);
            return true;
        }
        if (request == PICK_THEME) {
            List<Uri> chosen = code == Activity.RESULT_OK && intent != null ? picked(intent) : new ArrayList<>();
            if (chosen.size() == 1) photoBehind(chosen.get(0));
            return true;
        }
        if (request == PICK_STORY) {
            List<Uri> chosen = code == Activity.RESULT_OK && intent != null ? picked(intent) : new ArrayList<>();
            if (chosen.size() == 1) stories.picked(() -> {
                try (InputStream in = activity.getContentResolver().openInputStream(chosen.get(0))) {
                    return in == null ? null : AttachmentInput.read(in, -1);
                }
            });
            return true;
        }
        if (request == PICK) {
            NativeSendBar bar = target;
            target = null;
            if (bar != null && code == Activity.RESULT_OK && intent != null)
                hold(items(fromPhotos ? photos(picked(intent)) : picked(intent), asSticker), targetThread);
            return true;
        }
        if (request != EXPORT) return false;
        Uri uri = code == Activity.RESULT_OK && intent != null ? intent.getData() : null;
        if (uri != null && !"content".equals(uri.getScheme())) uri = null;
        final Uri document = uri;
        MediaData data = exporting;
        exporting = null;
        // What is written from here is watched until it is written, whatever is saved next.
        MessageGone watch = exportWatch;
        java.util.concurrent.atomic.AtomicBoolean removed = exportRemoved;
        exportWatch = null;
        if (data == null || document == null) {
            if (data != null) data.release();
            if (watch != null) watch.stop();
        }
        if (data != null && document != null) files.execute(() -> {
            try {
                try (OutputStream out = activity.getContentResolver().openOutputStream(document,"wt")) {
                    if (out == null) throw new IOException();
                    data.writeTo(out);
                }
                activity.runOnUiThread(() -> note("File saved"));
            } catch (Exception failed) {
                // Half a file is worse than none. The provider may refuse; then it stays empty or short.
                try { android.provider.DocumentsContract.deleteDocument(activity.getContentResolver(), document); }
                catch (Exception kept) { /* Told below. */ }
                activity.runOnUiThread(() -> note(removed != null && removed.get()
                        ? "This attachment was removed" : "Could not save file"));
            }
            finally {
                data.release();
                activity.runOnUiThread(() -> { if (watch != null) watch.stop(); });
            }
        });
        return true;
    }

    /** What the picker chose, in the order it gives. */
    private static List<Uri> picked(Intent intent) {
        List<Uri> chosen = new ArrayList<>();
        android.content.ClipData clip = intent.getClipData();
        if (clip != null) {
            for (int i = 0; i < clip.getItemCount(); i++) {
                Uri uri = clip.getItemAt(i).getUri();
                if (uri != null) chosen.add(uri);
            }
        }
        if (chosen.isEmpty() && intent.getData() != null) chosen.add(intent.getData());
        for (Uri uri : chosen) if (!"content".equals(uri.getScheme())) return new ArrayList<>();
        return chosen;
    }

    /** The photo picker offers every video; this leaves what the file picker's filter would have. */
    private List<Uri> photos(List<Uri> chosen) {
        List<Uri> kept = new ArrayList<>();
        for (Uri uri : chosen) if (AttachChoices.photo(activity.getContentResolver().getType(uri))) kept.add(uri);
        if (kept.size() < chosen.size()) note("Only photos and videos can be chosen here");
        return kept;
    }

    /**
     * Everything that was picked waits above the message box of its chat, whatever it is: nothing opens, and what is
     * written in the box goes with it.
     */
    private void hold(List<MediaSends.Item> items, String thread) {
        MediaSends sends = MediaSends.of(activity);
        List<MediaSends.Item> held = sends.held(account, thread);
        for (MediaSends.Item item : items) {
            if (held.size() >= AttachChoices.MOST) {
                item.close();
                note("Up to " + AttachChoices.MOST + " files at a time.");
                continue;
            }
            held.add(item);
            sends.look(item, MediaSends.ROW_EDGE, look -> { if (heldRow != null) heldRow.refresh(); });
        }
        if (heldRow == null) return;
        heldRow.refresh();
        heldRow.showNewest();
    }

    private List<MediaSends.Item> items(List<Uri> chosen, boolean sticker) {
        List<MediaSends.Item> items = new ArrayList<>(chosen.size());
        for (Uri uri : chosen) {
            MediaSends.Item item = new MediaSends.Item(uri);
            item.sticker = sticker;
            item.asVideo = targetMedia;
            items.add(item);
        }
        return items;
    }

    private static final String NOT_NOW = "This chat can\u2019t take it right now";

    private final HeldRow.Host holding = new HeldRow.Host() {
        @Override public List<MediaSends.Item> held(String thread) { return MediaSends.of(activity).held(account, thread); }

        @Override public String send(String thread, List<MediaSends.Item> items, String words) {
            String caption = ShareInput.caption(words);
            if (caption == null) { note("Please shorten this caption."); return null; }
            String left = MediaSends.of(activity).send(composerBar, thread, items, caption, null);
            if (left == null) note(NOT_NOW);
            else items.clear();
            return left;
        }

        @Override public void open(String thread, MediaSends.Item item) { WebChatTools.this.open(thread, item); }
    };

    /** One of the files above the message box over the whole screen. */
    private void open(String thread, MediaSends.Item item) {
        NativeSendBar bar = composerBar;
        List<MediaSends.Item> held = MediaSends.of(activity).held(account, thread);
        if (gone() || preview != null || bar == null || !bar.shows(thread) || !held.contains(item)) return;
        bar.hideKeyboard();
        preview = new SendPreview(activity, palette, MediaSends.of(activity), held, item, bar.encrypted(), new SendPreview.Host() {
            @Override public void send() { bar.sendNow(); }
            @Override public void edit(MediaSends.Item chosen) { editPhoto(chosen, thread); }
            @Override public void changed() { heldRow.refresh(); }
            @Override public void closed(String words) {
                preview = null;
                if (bar.shows(thread)) bar.words(words);
                heldRow.refresh();
            }
        });
        preview.show(bar.words());
    }

    /** What is said before a file whose location and camera entries could not all be taken out is sent. */
    static final String METADATA_WARNING = "The original file may include location or other metadata.";

    private static String sendLimit(boolean encrypted) {
        return (LargeAttachment.limit(encrypted) / 1_000_000) + " MB";
    }

    /** The box for one copy. Hiding it leaves the copy running; Cancel and Back give it up. */
    boolean gone() { return disposed || activity.isFinishing() || activity.isDestroyed(); }

    /** Whether the box of this copy or conversion is still wanted. */
    boolean preparing(LargeAttachment.Watch watch) { return preparing.containsKey(watch) && !disposed; }

    LargeAttachment.Watch preparingBox() {
        LargeAttachment.Watch watch = new LargeAttachment.Watch();
        AlertDialog box = new ChatQuestion(activity).setTitle("Preparing file").setMessage("Preparing\u2026")
                .setNegativeButton("Cancel", (d, which) -> watch.cancel()).setPositiveButton("Hide", null).create();
        box.setOnCancelListener(d -> watch.cancel());
        preparing.put(watch, box);
        box.show();
        voiceTick.post(new Runnable() {
            @Override public void run() {
                if (disposed || !box.isShowing()) return;
                String line = MediaProgress.line(watch.progress());
                if (watch.percent >= 0) box.setMessage("Making the video smaller\u2026 " + watch.percent + "%");
                else if (line != null) box.setMessage("Preparing\u2026 " + line);
                voiceTick.postDelayed(this, 200);
            }
        });
        return watch;
    }

    void prepared(LargeAttachment.Watch watch) {
        AlertDialog box = preparing.remove(watch);
        if (box != null && box.isShowing() && !activity.isDestroyed()) box.dismiss();
    }

    // ---- the photo editor -----------------------------------------------------------------------

    /** Reads the picture for the screen off the main thread, then puts the editor up. */
    private void openEditor(PhotoDraft draft) {
        draft.editing = true;
        byte[] file = draft.copy();
        if (file == null) return;
        try {
            files.execute(() -> {
                Bitmap decoded = null;
                int[] size = null;
                try {
                    size = PhotoRender.size(file);
                    if (size != null) decoded = sample(file, EDIT_EDGE);
                } catch (RuntimeException | OutOfMemoryError failed) { /* Said below. */ }
                finally { Arrays.fill(file, (byte)0); }
                Bitmap preview = decoded;
                int[] full = size;
                activity.runOnUiThread(() -> showEditor(draft, preview, full));
            });
        } catch (RejectedExecutionException closing) { Arrays.fill(file, (byte)0); }
    }

    private void showEditor(PhotoDraft draft, Bitmap preview, int[] size) {
        if (disposed || photo != draft || editor != null || activity.isFinishing() || activity.isDestroyed()) {
            if (preview != null) preview.recycle();
            return;
        }
        if (preview == null) {
            askAboutPhoto(new ChatQuestion(activity).setTitle("This photo can’t be shown for editing now")
                    .setCancelable(false)
                    .setNegativeButton("Discard", (d, which) -> { if (photo == draft) dropPhoto(); })
                    .setPositiveButton("Try again", (d, which) -> { if (photo == draft) openEditor(draft); })
                    .create());
            return;
        }
        if (draft.edit == null) {
            draft.edit = new PhotoEdit(size[0], size[1]);
            draft.enter();
        }
        editor = new PhotoEditor(activity, palette, draft, preview, new PhotoEditor.Host() {
            public void done() { present(draft); }
            public void left() { present(draft); }
        });
        editor.show();
    }

    private void editPhoto(MediaSends.Item item, String thread) {
        if (item.draft != null) {
            photo = item.draft;
            photoItem = item;
            photo.enter();
            openEditor(photo);
            return;
        }
        MediaSends.of(activity).draft(item, thread, draft -> {
            if (draft == null) { note("This photo can\u2019t be edited"); return; }
            if (gone() || preview == null || item.draft != null) { draft.release(); return; }
            draft.item = item;
            item.draft = photo = draft;
            photoItem = item;
            openEditor(draft);
        });
    }

    /** Goes from the editor back to the preview, with the photo as it is shown. After a turn of the phone there is none yet. */
    private void present(PhotoDraft draft) {
        if (editor == null || photo != draft) return;
        MediaSends.Item item = photoItem;
        leavePhoto(false);
        if (preview == null) open(draft.thread, item);
        else preview.redrawn(item);
    }

    /** One question about the photo at a time. It goes when the photo or this screen does. */
    private void askAboutPhoto(AlertDialog next) {
        closePhotoQuestion();
        photoQuestion = next;
        next.show();
    }

    private void closePhotoQuestion() {
        if (photoQuestion != null) photoQuestion.dismiss();
        photoQuestion = null;
    }

    /** Gives up what was done to the photo; the file as it was picked stays. */
    private void dropPhoto() {
        PhotoDraft dropped = photo;
        MediaSends.Item item = photoItem;
        leavePhoto(false);
        if (item != null) {
            item.draft = null;
            item.look = null;
            MediaSends.of(activity).look(item, MediaSends.ROW_EDGE, look -> { if (heldRow != null) heldRow.refresh(); });
        }
        if (dropped != null) dropped.release();
        if (preview != null) preview.close();
    }

    /** Takes the editor and the preview down. The photo stays above the message box, with its edits. */
    private void leavePhoto() { leavePhoto(true); }

    private void leavePhoto(boolean all) {
        closePhotoQuestion();
        if (editor != null) editor.close();
        editor = null;
        if (photo != null) photo.editing = false;
        photo = null;
        photoItem = null;
        if (all && preview != null) preview.close();
    }

    /** For a screen that is being made again: the photo in the editor, or null. */
    PhotoDraft keepPhoto() {
        PhotoDraft kept = photo != null && photo.editing ? photo : null;
        leavePhoto();
        return kept;
    }

    /** Opens the editor on what the screen before left. */
    void restorePhoto(PhotoDraft kept) {
        if (disposed || photo != null || activity.isFinishing() || activity.isDestroyed()
                || MessengerSyncState.signingOut || kept.released()) return;
        photo = kept;
        photoItem = kept.item;
        openEditor(kept);
    }

    /** A selection is valid for one live session. Metadata is resolved on the
     * file worker, and only the selected item is downloaded. */
    interface MediaSource {
        long session();
        long avatarVersion(long session, String thread);
        long catalog(long session, StickerRecents.Entry item);
        byte[] sticker(long session, StickerRecents.Entry item);
        byte[] avatar(long session, String thread);
        long stamp(long session, NativeInbox.Message row);
        /** The token and the kind of each attachment, one after the other. Main thread. */
        default long[] pieces(long session, NativeInbox.Message row) {
            NativeWebSession.Part[] parts = parts(session, row);
            long[] pieces = new long[parts == null ? 0 : parts.length * 2];
            for (int i = 0; i < pieces.length; i += 2) {
                pieces[i] = parts[i / 2].token;
                pieces[i + 1] = parts[i / 2].kind;
            }
            return pieces;
        }
        NativeWebSession.Part[] parts(long session, NativeInbox.Message row);
        byte[] load(long session, NativeInbox.Message row, long token);
        byte[] preview(long session, NativeInbox.Message row, long token);
        /** The whole attachment, of any size, which the caller lets go of. Null when {@code transfer} says why. */
        /** A video that plays while it comes, or null. Blocks for its beginning. */
        default MediaPieces stream(long session, NativeInbox.Message row, long token) { return null; }
        default MediaData open(long session, NativeInbox.Message row, long token, MediaTransfer transfer) {
            return MediaData.of(load(session, row, token));
        }
        /** Whether the saved chat still lists the message in {@code tab} of {@link SharedMedia}. */
        default boolean listed(NativeInbox.Message row, int tab) { return true; }
        /** A view-once photo or video in memory, or null. Worker only; uses nothing up. */
        default byte[] viewOnce(long session, NativeInbox.Message row) { return null; }
        /** Whether it may be shown now, which uses up one opening. Worker only. */
        default boolean openViewOnce(long session, NativeInbox.Message row) { return false; }
        /** The preview picture of the message's card, or null. */
        default byte[] cardPicture(long session, NativeInbox.Message row) { return null; }
        boolean loop(long session, NativeInbox.Message row);
        /** The stated size of the attachment, or 0 when unknown. */
        default long size(long session, NativeInbox.Message row) { return 0; }
        /** The still an encrypted video points at, fetched on a worker, or null. */
        default byte[] poster(long session, NativeInbox.Message row) { return null; }
        /** The stated length of a video in seconds, or 0 when unknown. */
        default int seconds(long session, NativeInbox.Message row) { return 0; }
        /** A voice note's stated length and bars, as {@link NativeWebSession#voiceNative} gives them, or null. */
        default byte[] voice(long session, NativeInbox.Message row) { return null; }
    }

    private final class SessionMedia implements MediaSource {
        public long session() { return handle(); }
        public long catalog(long s, StickerRecents.Entry item) {
            return NativeWebSession.knownStickerNative(s, item.thread, item.id);
        }
        public byte[] sticker(long s, StickerRecents.Entry item) {
            return NativeWebSession.stickerNative(s,item.thread,item.id);
        }
        public long avatarVersion(long s, String thread) {
            return NativeWebSession.avatarVersionNative(s,thread);
        }
        public byte[] avatar(long s, String thread) { return NativeWebSession.mediaNative(s,thread,null); }
        public long stamp(long s, NativeInbox.Message row) {
            return NativeWebSession.mediaStampNative(s, row.threadId, row.id);
        }
        @Override public long[] pieces(long s, NativeInbox.Message row) {
            return NativeWebSession.mediaPiecesNative(s, row.threadId, row.id);
        }
        public NativeWebSession.Part[] parts(long s, NativeInbox.Message row) {
            return NativeWebSession.mediaPartsNative(s, row.threadId, row.id);
        }
        public byte[] load(long s, NativeInbox.Message row, long token) {
            byte[] data = NativeWebSession.mediaPartNative(s, row.threadId, row.id, token);
            // "Save photos": only what was loaded anyway, and only where that switch is on.
            saver.offer(row, data);
            return data;
        }
        @Override public MediaPieces stream(long s, NativeInbox.Message row, long token) {
            return MediaPieces.video(index -> NativeMedia.videoPieceNative(s, row.threadId, row.id, token, index));
        }
        @Override public MediaData open(long s, NativeInbox.Message row, long token, MediaTransfer transfer) {
            MediaData data = transfer.fetch(NativeMedia.SESSION, MediaFiles.in(activity.getNoBackupFilesDir()), s,
                    row.threadId, row.id, token);
            // As in load. What is only on disk is not offered: the saver works on bytes.
            if (data != null) saver.offer(row, data.bytes());
            return data;
        }
        @Override public boolean listed(NativeInbox.Message row, int tab) {
            // A message that is not saved is in no saved list: only the server's entry can go.
            if (row.unsaved) {
                long s = handle();
                SharedMediaScreen screen = sharedMedia;
                return screen == null || screen.done || s == 0 || parts(s, row) != null;
            }
            NativeGallery.Page page = NativeGallery.currentNative(inboxPath(), account, row.threadId, tab,
                    new String[] {row.id});
            if (page == null) return true;
            for (NativeInbox.Message found : page.rows) if (found.id.equals(row.id)) return true;
            return false;
        }
        public byte[] preview(long s, NativeInbox.Message row, long token) {
            return token == 0 ? NativeWebSession.thumbnailNative(s, row.threadId, row.id)
                    : NativeWebSession.plainPreviewNative(s, row.threadId, row.id, token);
        }
        @Override public byte[] viewOnce(long s, NativeInbox.Message row) {
            return NativeMedia.viewOnceNative(s, row.threadId, row.id);
        }
        @Override public boolean openViewOnce(long s, NativeInbox.Message row) {
            return NativeMedia.openViewOnceNative(s, row.threadId, row.id);
        }
        @Override public byte[] cardPicture(long s, NativeInbox.Message row) {
            return NativeWebSession.cardPictureNative(s, row.threadId, row.id);
        }
        @Override public byte[] voice(long s, NativeInbox.Message row) {
            return NativeWebSession.voiceNative(s, row.threadId, row.id);
        }
        public boolean loop(long s, NativeInbox.Message row) {
            return NativeWebSession.gifNative(s, row.threadId, row.id);
        }
        @Override public long size(long s, NativeInbox.Message row) {
            return NativeGallery.sizeNative(s, row.threadId, row.id);
        }
        @Override public byte[] poster(long s, NativeInbox.Message row) {
            return NativeGallery.posterNative(s, row.threadId, row.id);
        }
        @Override public int seconds(long s, NativeInbox.Message row) {
            return NativeGallery.secondsNative(s, row.threadId, row.id);
        }
    }

    @Override public long mediaStamp(NativeInbox.Message row) {
        long session = source.session();
        if (session == 0 || row.unsent || row.kind == NativeInbox.KIND_TEXT) return 0;
        if (row.whole != null) return row.part << 6 | 1;
        try { return source.stamp(session, row); }
        catch (RuntimeException | LinkageError unavailable) { return 0; }
    }

    @Override public void drop(ImageView view) { media.drop(view); }

    @Override public List<NativeInbox.Message> pieces(NativeInbox.Message row) {
        long session = source.session();
        long[] found;
        try { found = session == 0 || row.unsent ? null : source.pieces(session, row); }
        catch (RuntimeException | LinkageError unavailable) { found = null; }
        List<NativeInbox.Message> pieces = new ArrayList<>();
        for (int i = 0; found != null && i + 1 < found.length; i += 2) {
            int kind = found[i + 1] == 0 ? row.kind : (int) found[i + 1];
            if (!MediaAlbum.shows(kind)) return java.util.Collections.emptyList();
            pieces.add(row.piece(found[i], kind, i / 2));
        }
        return pieces.size() > 1 ? pieces : java.util.Collections.emptyList();
    }

    @Override public void openSet(List<NativeInbox.Message> set) {
        if (gone() || photoSet != null) return;
        // The viewer steps from the newest to the oldest.
        List<NativeInbox.Message> newestFirst = new ArrayList<>(set);
        java.util.Collections.reverse(newestFirst);
        photoSet = new PhotoSetPage(activity, palette, set, new PhotoSetPage.Pictures() {
            @Override public boolean show(ImageView view, NativeInbox.Message row, int width) {
                return media.preview(view, row, width, mediaStamp(row));
            }
            @Override public void drop(ImageView view) { media.drop(view); }
        }, row -> {
            viewerAround = newestFirst;
            openMedia(row);
        }, () -> photoSet = null);
    }

    @Override public void openMedia(NativeInbox.Message piece) {
        NativeInbox.Message row = piece.whole == null ? piece : piece.whole;
        long session = source.session();
        if (session == 0 || row.unsent) { note("Reconnect to open this attachment"); return; }
        if (!MediaAlbum.shows(row.kind)) { openPart(session, row, null, Then.SHOW); return; }
        // The viewer is up at once and fetches what it shows itself; no box comes before it.
        long opened = ++mediaGeneration;
        try {
            LOOKS.execute(() -> {
                NativeWebSession.Part[] parts = null;
                try { parts = source.parts(session, row); }
                catch (RuntimeException | LinkageError unavailable) { /* Said by the other way of opening it. */ }
                NativeWebSession.Part[] found = parts;
                activity.runOnUiThread(() -> {
                    if (gone() || opened != mediaGeneration || session != source.session()) return;
                    NativeWebSession.Part wanted = found != null && found.length == 1 ? found[0] : null;
                    if (found != null && piece.whole != null) for (NativeWebSession.Part part : found) if (part.token == piece.part) wanted = part;
                    if (wanted != null && MediaAlbum.shows(wanted.kind)) view(session, row, found, wanted);
                    else openPart(session, row, null, Then.SHOW);
                });
            });
        } catch (RejectedExecutionException closing) { /* The screen is going away. */ }
    }

    /**
     * Fetches a view-once photo or video into memory and shows it. An opening is used up only once the bytes
     * are here, can be read and are still wanted; a failure or leaving before that uses nothing.
     */
    @Override public void openOnce(NativeInbox.Message row) {
        long session = source.session();
        if (session == 0 || row.unsent) { note("Reconnect to open this attachment"); return; }
        // The sender is told of an opening, so it is a send.
        if (!senders.get().allowed()) { note("Turn on Allow sending to open this."); return; }
        if (viewingOnce != null || playback != null) return;
        sounding.pause();
        AlertDialog waiting = new ChatQuestion(activity).setMessage("Opening attachment…")
                .setNegativeButton("Cancel", null).create();
        long opened = ++mediaGeneration;
        playback = waiting;
        waiting.setOnDismissListener(d -> {
            if (playback == waiting) { ++mediaGeneration; playback = null; }
            if (dialog == waiting) dialog = null;
        });
        show(waiting);
        boolean video = row.kind == NativeInbox.KIND_ONCE_VIDEO || row.kind == NativeInbox.KIND_REPLAY_VIDEO;
        bulk.execute(() -> {
            byte[] got = null;
            Drawable picture = null;
            boolean allowed = false;
            try {
                if (session == source.session() && opened == mediaGeneration) got = source.viewOnce(session, row);
                if (got != null && !video) picture = picture(got, ViewerMath.DECODE_LIMIT);
                allowed = got != null && (video || picture != null) && opened == mediaGeneration
                        && session == source.session() && source.openViewOnce(session, row);
            } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) {
                allowed = false;
            }
            byte[] data = got;
            Drawable shown = picture;
            boolean show = allowed;
            activity.runOnUiThread(() -> {
                boolean wanted = !disposed && opened == mediaGeneration && playback == waiting && waiting.isShowing()
                        && !activity.isFinishing() && !activity.isDestroyed();
                waiting.dismiss();
                if (wanted && show) {
                    viewingOnce = ViewOnceScreen.show(activity, data, shown, () -> viewingOnce = null);
                    return;
                }
                if (data != null) Arrays.fill(data, (byte) 0);
                if (wanted) note("Couldn\u2019t open this. Try again.");
            });
        });
    }

    private void choosePart(long session, NativeInbox.Message row, NativeWebSession.Part[] choices, Then then) {
        String[] labels = new String[choices.length];
        for (int i = 0; i < choices.length; i++)
            labels[i] = (i + 1) + ". " + AttachmentExport.label(choices[i]);
        AlertDialog picker = new ChatQuestion(activity).setTitle(choices.length + " attachments")
                .setItems(labels, (d, i) -> {
                    if (playback != d || session != source.session() || disposed) return;
                    if (then == Then.SHOW && MediaAlbum.shows(choices[i].kind)) view(session, row, choices, choices[i]);
                    else openPart(session, row, choices[i], then);
                }).setNegativeButton("Cancel", null).create();
        playback = picker;
        picker.setOnDismissListener(d -> {
            if (playback == picker) playback = null;
            if (dialog == picker) dialog = null;
        });
        show(picker);
    }

    /** What a fetched attachment is for. */
    private enum Then { SHOW, FORWARD, COPY }

    private void openPart(long session, NativeInbox.Message row, NativeWebSession.Part selection, Then then) {
        sounding.pause();
        AlertDialog waiting = new ChatQuestion(activity).setMessage("Opening attachment…")
                .setNegativeButton("Cancel", null).create();
        long opened = ++mediaGeneration;
        // Tapped, so of any size on any network.
        MediaTransfer transfer = opening = new MediaTransfer(false);
        playback = waiting;
        waiting.setOnDismissListener(d -> {
            transfer.cancel();
            if (playback == waiting) { ++mediaGeneration; playback = null; }
            if (dialog == waiting) dialog = null;
        });
        show(waiting);
        report(waiting, transfer);
        bulk.execute(() -> {
            NativeWebSession.Part part = selection;
            MediaData got = null;
            boolean loop = false;
            byte[] heard = null;
            try {
                if (part == null && session == source.session() && opened == mediaGeneration) {
                    NativeWebSession.Part[] choices = source.parts(session, row);
                    if (choices != null && choices.length > 1) {
                        activity.runOnUiThread(() -> {
                            if (playback != waiting || !waiting.isShowing()) return;
                            waiting.dismiss();
                            if (opened == mediaGeneration && session == source.session() && !disposed
                                    && !activity.isFinishing() && !activity.isDestroyed())
                                choosePart(session, row, choices, then);
                        });
                        return;
                    }
                    if (choices != null && choices.length == 1) part = choices[0];
                }
                // Photos, GIFs and videos open full screen, which fetches them itself.
                if (then == Then.SHOW && part != null && MediaAlbum.shows(part.kind)) {
                    NativeWebSession.Part shown = part;
                    activity.runOnUiThread(() -> {
                        if (playback != waiting || !waiting.isShowing()) return;
                        boolean wanted = opened == mediaGeneration;
                        waiting.dismiss();
                        if (wanted) view(session, row, new NativeWebSession.Part[] {shown}, shown);
                    });
                    return;
                }
                if (part != null && session == source.session() && opened == mediaGeneration) {
                    got = source.open(session, row, part.token, transfer);
                    loop = got != null && part.kind == NativeInbox.KIND_VIDEO && part.token == 0
                            && source.loop(session, row);
                    if (then == Then.FORWARD && got != null && part.kind == NativeInbox.KIND_VOICE && part.token == 0)
                        heard = source.voice(session, row);
                }
            } catch (RuntimeException | LinkageError | OutOfMemoryError unavailable) {
                if (got != null) got.release();
                got = null;
            }
            final MediaData data = got;
            final NativeWebSession.Part selected = part;
            final boolean animate = loop;
            final byte[] sound = heard;
            boolean still = then == Then.SHOW && data != null && (selected.kind == NativeInbox.KIND_STICKER
                    || GifTranscoder.isGif(data.head()));
            Drawable result = still ? picture(data, ViewerMath.DECODE_LIMIT) : null;
            activity.runOnUiThread(() -> {
                if (disposed || opened != mediaGeneration || playback != waiting || !waiting.isShowing()
                        || activity.isFinishing() || activity.isDestroyed()) {
                    if (data != null) data.release();
                    waiting.dismiss();
                    return;
                }
                waiting.dismiss();
                if (data == null || session != source.session()) {
                    if (data != null) data.release();
                    note(MediaProgress.refusal(transfer.failure()));
                    return;
                }
                if (then == Then.COPY) {
                    copyFile(row, selected, data, AttachmentExport.suggest(selected.kind,
                            AttachmentExport.filename(selected, row.body), data.head(), animate));
                    data.release();
                } else if (then == Then.FORWARD) forwardFile(new ForwardFlow.Original(selection == null ? row.id : null), selected, row.body, data, animate, sound);
                else present(row, selected, data, result, animate);
            });
        });
    }

    /** Says in the waiting dialog how far a large download is. */
    private void report(AlertDialog waiting, MediaTransfer transfer) {
        Handler main = new Handler(Looper.getMainLooper());
        main.postDelayed(new Runnable() {
            @Override public void run() {
                if (disposed || !waiting.isShowing()) return;
                String line = MediaProgress.line(transfer.progress());
                if (line != null) waiting.setMessage("Opening attachment… " + line);
                main.postDelayed(this, 200);
            }
        }, 200);
    }

    /**
     * Runs {@code gone} once the message is unsent, deleted or expired, until the returned action is run.
     */
    private Runnable watch(NativeInbox.Message row, NativeWebSession.Part part, Runnable gone) {
        int tab = part.kind == NativeInbox.KIND_DOCUMENT || part.kind == NativeInbox.KIND_AUDIO
                || part.kind == NativeInbox.KIND_VOICE ? SharedMedia.FILES
                : part.kind == NativeInbox.KIND_IMAGE || part.kind == NativeInbox.KIND_VIDEO ? SharedMedia.MEDIA : -1;
        if (tab < 0) return () -> {};
        Handler main = new Handler(Looper.getMainLooper());
        boolean[] over = new boolean[1];
        Runnable check = () -> {
            if (over[0]) return;
            try {
                files.execute(() -> {
                    boolean listed = true;
                    try { listed = source.listed(row, tab); }
                    catch (RuntimeException | LinkageError unreadable) { /* The next change asks. */ }
                    if (!listed) activity.runOnUiThread(() -> { if (!over[0]) gone.run(); });
                });
            } catch (RejectedExecutionException closing) { /* The dialog is going too. */ }
        };
        Runnable changed = () -> main.post(check);
        NativeInbox.Changes changes = NativeInbox.Changes.observe(inboxPath(), account, changed);
        // The listeners are held weakly: the returned action keeps this one for as long as it is wanted.
        return () -> {
            over[0] = true;
            changes.remove(changed);
        };
    }

    /** Takes {@code data} over, and lets go of it when the dialog closes. */
    private void present(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, Drawable image,
            boolean loop) {
        String filename = AttachmentExport.filename(part, row.body);
        String title = loop || image != null && GifTranscoder.isGif(data.head()) ? "GIF"
                : part.kind == NativeInbox.KIND_DOCUMENT ? filename : NativeInbox.Message.placeholder(part.kind);
        AttachmentExport copy = AttachmentExport.suggest(part.kind, filename, data.head(), loop);
        AlertDialog.Builder builder = new ChatQuestion(activity).setTitle(title)
                .setNegativeButton("Close",null).setPositiveButton("Save a copy", (d,w) -> saveCopy(row, part, data, copy))
                .setNeutralButton("Share", (d,w) -> shareFile(row, part, data, copy));
        Runnable release = () -> {};
        View content = null;
        if (image != null) {
            ImageView view = new ImageView(activity);
            view.setAdjustViewBounds(true);
            view.setMaxHeight(dp(480));
            view.setContentDescription(title);
            if (image instanceof LegacyGif) view.setLayerType(View.LAYER_TYPE_SOFTWARE, null);
            view.setImageDrawable(image);
            if (image instanceof Animatable) {
                Animatable animation = (Animatable)image;
                LinearLayout review = new LinearLayout(activity);
                review.setOrientation(LinearLayout.VERTICAL);
                review.addView(view, new LinearLayout.LayoutParams(-1, -2));
                Button toggle = new Button(activity);
                toggle.setText("Pause");
                toggle.setOnClickListener(v -> {
                    if (animation.isRunning()) { animation.stop(); toggle.setText("Play"); }
                    else { animation.start(); toggle.setText("Pause"); }
                });
                review.addView(toggle);
                content = review;
                animation.start();
                release = animation::stop;
            } else content = view;
        } else if (part.kind == NativeInbox.KIND_AUDIO || part.kind == NativeInbox.KIND_VOICE) {
            ChatPlayer player = new ChatPlayer(activity,data,false,false);
            content = player;
            release = player::release;
        } else builder.setMessage(android.text.format.Formatter.formatFileSize(activity,data.length()));
        if (content != null) builder.setView(content);
        AlertDialog viewer = builder.create();
        Runnable cleanup = release;
        Runnable unwatch = watch(row, part, () -> {
            data.revoke();
            viewer.dismiss();
            note("This attachment was removed");
        });
        playback = viewer;
        viewer.setOnDismissListener(d -> {
            unwatch.run();
            cleanup.run();
            data.release();
            if (dialog == viewer) dialog = null;
            if (playback == viewer) playback = null;
        });
        show(viewer);
    }

    /** Looks only at the saved chats, so that it can outlive this screen without holding it. */
    private static MessageGone.Look saved(String inbox, String account, String thread, String message, int tab) {
        return () -> {
            NativeGallery.Page page = NativeGallery.currentNative(inbox, account, thread, tab, new String[] {message});
            if (page == null) return true;
            for (NativeInbox.Message found : page.rows) if (found.id.equals(message)) return true;
            return false;
        };
    }

    /** Whether the message an attachment was taken from is still there. */
    private MessageGone.Look stillThere(NativeInbox.Message row, NativeWebSession.Part part) {
        int tab = row.unsaved ? -1 : tab(part.kind);
        SharedMediaScreen screen = row.unsaved ? sharedMedia : null;
        if (tab >= 0 && source instanceof SessionMedia)
            return saved(inboxPath(), account, row.threadId, row.id, tab);
        MediaSource from = source;
        if (tab >= 0) return () -> from.listed(row, tab);
        // A sticker is in no list, so its attachment is asked for, which needs the session.
        long session = from.session();
        return () -> session == 0 || from.session() != session || screen != null && screen.done
                || from.parts(session, row) != null;
    }

    private static int tab(int kind) {
        return kind == NativeInbox.KIND_DOCUMENT || kind == NativeInbox.KIND_AUDIO || kind == NativeInbox.KIND_VOICE
                ? SharedMedia.FILES : kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_VIDEO
                ? SharedMedia.MEDIA : -1;
    }

    /** The copy another app may read goes with its message, also after this screen has. */
    private static MessageGone dropWhenGone(Context app, Uri published, String inbox, String account,
            MessageGone.Look there) {
        Handler main = new Handler(Looper.getMainLooper());
        MessageGone watch = MessageGone.watch(inbox, account, there, LOOKS, main::post,
                () -> SharedFileProvider.drop(app, published));
        // The copy is erased by then anyway.
        main.postDelayed(watch::stop, ShareOut.LIFETIME_MS);
        return watch;
    }

    /** Asks Android where to write; a share of {@code data} is kept until the answer. */
    private void saveCopy(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, AttachmentExport copy) {
        forgetExport();
        if (exporting != null) exporting.release();
        MediaData mine = exporting = data.share();
        if (exporting == null) { note("Could not save file"); return; }
        // Unsent while the picker is open, or while it is written: nothing of it is saved.
        java.util.concurrent.atomic.AtomicBoolean removed = exportRemoved = new java.util.concurrent.atomic.AtomicBoolean();
        exportWatch = MessageGone.watch(inboxPath(), account, stillThere(row, part), LOOKS, voiceTick::post, () -> {
            removed.set(true);
            mine.revoke();
        });
        try {
            activity.startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE).setType(copy.mime)
                    .putExtra(Intent.EXTRA_TITLE,copy.name), EXPORT);
        } catch (RuntimeException e) {
            forgetExport();
            exporting.release();
            exporting = null;
            note("Could not open file picker");
        }
    }

    private void forgetExport() {
        if (exportWatch != null) exportWatch.stop();
        exportWatch = null;
    }

    /**
     * A picture from what is held. A large one is decoded from its file, smaller than its own size, and an
     * animated one shows its first frame. Worker only.
     */
    private Drawable picture(MediaData data, int edge) {
        byte[] bytes = data.bytes();
        if (bytes != null) return picture(bytes, edge);
        try {
            Bitmap bitmap = sample(data, edge);
            return bitmap == null ? null : new BitmapDrawable(activity.getResources(), bitmap);
        } catch (RuntimeException | OutOfMemoryError undecodable) { return null; }
    }

    /** A still or animated picture no longer than {@code edge}, or null. Worker only. */
    private Drawable picture(byte[] data, int edge) {
        try {
            Drawable image = null;
            if (Build.VERSION.SDK_INT >= 28) image = Animated.decode(data, edge);
            else if (GifTranscoder.isGif(data)) image = LegacyGif.decode(data);
            if (image == null) {
                Bitmap bitmap = sample(data, edge);
                if (bitmap != null) image = new BitmapDrawable(activity.getResources(), bitmap);
            }
            return image;
        } catch (Exception | OutOfMemoryError undecodable) { return null; }
    }

    /** Opens the full-screen viewer on {@code chosen}, one of the message's {@code parts}. */
    private void view(long session, NativeInbox.Message row, NativeWebSession.Part[] parts,
            NativeWebSession.Part chosen) {
        if (disposed || viewer != null || session != source.session()
                || activity.isFinishing() || activity.isDestroyed()) return;
        sounding.pause();
        List<NativeWebSession.Part> media = MediaAlbum.media(parts);
        java.util.List<NativeInbox.Message> around = viewerAround;
        viewerAround = null;
        MediaAlbum album = around != null && around.contains(row)
                ? MediaAlbum.among(around, row, media, session, media.indexOf(chosen))
                : new MediaAlbum(row, media, session, media.indexOf(chosen));
        viewer = new MediaViewer(activity, account, row.threadId, album, new ViewerHost(), () -> viewer = null);
        viewer.show();
    }

    /** For a screen that is being made again: where the open viewer is, with its file, or null. */
    ViewerKept keepViewer() {
        if (viewer == null) {
            // Turned again before the details it waits for were back.
            ViewerKept waiting = waitingViewer;
            waitingViewer = null;
            return waiting;
        }
        ViewerKept.Origin origin = sharedMedia != null && !sharedMedia.done
                ? ViewerKept.Origin.SHARED_MEDIA : ViewerKept.Origin.CHAT;
        ViewerKept kept = viewer.keep();
        if (kept != null) kept.origin = origin;
        return kept;
    }

    /**
     * Opens the viewer of the screen before, or wipes what it left. One opened from a chat's shared media goes
     * over a new shared media screen, which goes over the details that were under it, so Back returns there.
     */
    void restoreViewer(ViewerKept kept) {
        if (disposed || viewer != null || activity.isFinishing() || activity.isDestroyed()
                || MessengerSyncState.signingOut) {
            kept.release();
            return;
        }
        if (kept.waits(detailsThread != null && details == null)) {
            // The details are still being made and would come up over it.
            if (waitingViewer != null) waitingViewer.release();
            waitingViewer = kept;
            return;
        }
        if (kept.origin == ViewerKept.Origin.SHARED_MEDIA) sharedMedia(kept.thread);
        viewer = new MediaViewer(activity, account, kept.thread, kept.album, new ViewerHost(), () -> viewer = null);
        viewer.show(kept);
    }

    private void bringBackViewer() {
        ViewerKept waiting = waitingViewer;
        waitingViewer = null;
        if (waiting != null) restoreViewer(waiting);
    }

    private final class ViewerHost implements MediaViewer.Host {
        public long handle() { return source.session(); }
        public long stamp(NativeInbox.Message row) { return mediaStamp(row); }
        public <V extends ImageView & ChatMedia.Tile> boolean tile(V view, NativeInbox.Message row, long stamp) {
            return media.tile(view, row, stamp);
        }
        public void drop(ImageView view) { media.drop(view); }
        public NativeWebSession.Part[] parts(long session, NativeInbox.Message row) { return source.parts(session, row); }
        public boolean listing() { return sharedMedia != null; }
        public MediaData open(long session, NativeInbox.Message row, long token, MediaTransfer transfer) {
            return source.open(session, row, token, transfer);
        }
        public MediaPieces stream(long session, NativeInbox.Message row, long token) {
            return source.stream(session, row, token);
        }
        public boolean loop(long session, NativeInbox.Message row) { return source.loop(session, row); }
        public Drawable picture(MediaData data, int edge) { return WebChatTools.this.picture(data, edge); }
        public boolean canForward(NativeInbox.Message row) { return WebChatTools.this.canForward(row); }
        public void forward(NativeInbox.Message row, NativeWebSession.Part part, MediaData data, boolean loop) {
            MediaData mine = data.share();
            if (mine == null) return;
            long session = source.session();
            try {
                files.execute(() -> {
                    NativeWebSession.Part[] all = null;
                    try { all = source.parts(session, row); }
                    catch (RuntimeException | LinkageError unavailable) { /* Forwarded as one of several. */ }
                    boolean whole = all != null && all.length == 1;
                    activity.runOnUiThread(() -> {
                        if (gone()) { mine.release(); return; }
                        forwardFile(new ForwardFlow.Original(whole ? row.id : null), part, row.body, mine, loop, null);
                    });
                });
            } catch (RejectedExecutionException closing) { mine.release(); }
        }
        public void share(NativeInbox.Message row, NativeWebSession.Part part, MediaData data,
                AttachmentExport copy) { shareFile(row, part, data, copy); }
        public void copy(NativeInbox.Message row, NativeWebSession.Part part, MediaData data,
                AttachmentExport copy) { copyFile(row, part, data, copy); }
        public void gallery(MediaData data, AttachmentExport copy) { saveToGallery(data, copy); }
        public void export(NativeInbox.Message row, NativeWebSession.Part part, MediaData data,
                AttachmentExport copy) { saveCopy(row, part, data, copy); }
        public void showInChat(NativeInbox.Message row) {
            if (sharedMedia != null) sharedMedia.dismiss();
        if (photoSet != null) photoSet.dismiss();
            if (!disposed && showInChat != null) showInChat.accept(row);
        }
        public ViewerAnswer answer(NativeInbox.Message row) {
            return disposed || answers == null || MessengerSyncState.signingOut ? null : answers.apply(row);
        }
        public boolean reply(ViewerAnswer answer) {
            // The viewer may have come from a chat's details, which would cover the composer.
            if (sharedMedia != null) sharedMedia.dismiss();
        if (photoSet != null) photoSet.dismiss();
            closeDetails();
            if (disposed || !answer.reply()) return false;
            if (composerBar != null) composerBar.keyboardOnReturn();
            return true;
        }
    }

    // Keep references to newer framework classes out of the API 26 path.
    private static final class Animated {
        static Drawable decode(byte[] data, int limit) throws IOException {
            // The decoder can continue reading an animated source after dismissal.
            // Only animated formats need a buffer independent of the export bytes.
            byte[] sourceBytes = GifTranscoder.isGif(data) || StickerTray.isWebp(data) ? data.clone() : data;
            Drawable decoded = ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(sourceBytes)), (decoder,info,source) -> {
                int width = info.getSize().getWidth(), height = info.getSize().getHeight();
                if (width>32768 || height>32768) throw new IllegalArgumentException();
                int edge = Math.max(width,height);
                if (edge>limit) decoder.setTargetSampleSize((edge+limit-1)/limit);
            });
            if (decoded instanceof AnimatedImageDrawable && GifTranscoder.isGif(data))
                ((AnimatedImageDrawable)decoded).setRepeatCount(AnimatedImageDrawable.REPEAT_INFINITE);
            return decoded;
        }
    }
}
