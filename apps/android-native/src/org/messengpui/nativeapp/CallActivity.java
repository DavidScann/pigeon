package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.annotation.SuppressLint;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.io.File;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;

/**
 * A call with one person, with or without video, made here or ringing, or the voice call of a group. This draws the
 * screen; a {@link CallCarrier} carries the call behind it. Leaving the screen keeps the call, under
 * {@link CallService}.
 *
 * <p>It runs in a process of its own, which is gone when the call is over, with browser data of its own, of
 * which {@link CallProfile} says what stays.
 */
public final class CallActivity extends Activity {
    static final String EXTRA_ACCOUNT = "account", EXTRA_PEER = "peer", EXTRA_THREAD = "thread", EXTRA_NAME = "name";
    /** Of a call from the other person: which one it is, until when it rings, and whether it is answered. */
    static final String EXTRA_TOKEN = "token", EXTRA_UNTIL = "until", EXTRA_ANSWER = "answer";
    static final String EXTRA_VIDEO = "video";
    /** The call is that of a group, whose id is the peer. */
    static final String EXTRA_GROUP = "group";
    private static final String ACTION_RING_OVER = "org.messengpui.nativeapp.RING_OVER";
    private static final int ASK_MICROPHONE = 1, ASK_CAMERA = 2;
    private static final long FAREWELL_MS = 1_200, KEYS_MS = 4_000;

    /** The call under way in this process, for {@link CallService}. */
    static CallActivity current;

    private final Handler main = new Handler(Looper.getMainLooper());
    private CallAudio audio;
    private PowerManager.WakeLock nearEar;
    private CallCarrier browser;
    private FrameLayout root;
    private CallStage stage;
    private TextView mute, sound, camera;
    private android.widget.PopupWindow choosing;
    private String token;
    private boolean incoming, ringing, muted, closing, left;
    /** Whether this side's camera is meant to be on, whether the page was told, and whether it is. */
    private boolean wanted, asked, filming;
    /** Whether there are pictures to see, and whether one is of the other person. */
    private boolean pictures, them;
    boolean group;
    /** Of a group: who is in its call, as last said, the saved chat that names them, and their pictures. */
    private String[] guests = {};
    private ChatManageFlow.Chat members;
    private final Map<String, Bitmap> faces = new HashMap<>();
    /** Whose picture was looked for already. */
    private final java.util.Set<String> looked = new java.util.HashSet<>();
    private final java.util.concurrent.ExecutorService reads = java.util.concurrent.Executors.newSingleThreadExecutor();
    private CallPeople list;
    private android.app.Dialog opened;
    private final Runnable hideKeys = () -> controls(false);
    /** The other person's picture, or null. */
    Bitmap picture;
    private final BroadcastReceiver ringOver = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            if (closing || !token.equals(intent.getStringExtra(EXTRA_TOKEN)) || !ringing && !intent.getBooleanExtra(EXTRA_ANSWER, false)) return;
            hangUp();
        }
    };
    /** A screen of the app came up and wants to know of the call. */
    private final BroadcastReceiver asks = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) { said(); }
    };
    private boolean released;
    private long talkingSince, talkingFrom;

    @SuppressLint("UnspecifiedRegisterReceiverFlag") // Older versions have no such flag; the sender names this app.
    @SuppressWarnings("deprecation")
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        String peer = getIntent().getStringExtra(EXTRA_PEER);
        // One that Android closed for want of memory is over. It never calls again by itself.
        CallActivity last = current;
        if (state != null || last != null && !last.closing || CallHandoff.links(peer).isEmpty()) { finish(); return; }
        current = this;
        // The screen of the last call can still be on its way out.
        if (last != null) last.release();
        token = String.valueOf(getIntent().getStringExtra(EXTRA_TOKEN));
        incoming = getIntent().hasExtra(EXTRA_TOKEN);
        hidden = incoming && !named();
        group = getIntent().getBooleanExtra(EXTRA_GROUP, false);
        boolean video = getIntent().getBooleanExtra(EXTRA_VIDEO, false);
        // Pictures of a group are not taken yet.
        wanted = video && !group;
        // A call is answered and ended without unlocking the phone.
        if (Build.VERSION.SDK_INT >= 27) { setShowWhenLocked(true); setTurnScreenOn(incoming); }
        else getWindow().addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED | (!incoming ? 0 : WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON));
        setVolumeControlStream(android.media.AudioManager.STREAM_VOICE_CALL);
        // The ground goes behind the phone's own bars.
        getWindow().setStatusBarColor(0);
        getWindow().setNavigationBarColor(0);
        if (Build.VERSION.SDK_INT >= 29) getWindow().setNavigationBarContrastEnforced(false);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        draw();
        IntentFilter questions = new IntentFilter(CallBar.ACTION_ASK);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(asks, questions, RECEIVER_NOT_EXPORTED); else registerReceiver(asks, questions);
        if (!incoming) { inCall(); return; }
        IntentFilter filter = new IntentFilter(ACTION_RING_OVER);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(ringOver, filter, RECEIVER_NOT_EXPORTED); else registerReceiver(ringOver, filter);
        // It takes a while to open, so it does while this still rings. Nobody goes into the call of a group before that.
        if (!group && !browse()) return;
        if (getIntent().getBooleanExtra(EXTRA_ANSWER, false)) { answer(); return; }
        long rings = getIntent().getLongExtra(EXTRA_UNTIL, 0) - System.currentTimeMillis();
        if (rings <= 0) { finish(); return; }
        ringing = true;
        stage.say(video ? "Video call" : "Audio call");
        stage.waiting(true);
        stage.key(ChatHeaderIcon.Icon.HANG_UP, "Decline", CallStage.RED, view -> decline());
        stage.key(wanted ? ChatHeaderIcon.Icon.VIDEO : ChatHeaderIcon.Icon.PHONE, "Answer", CallStage.GREEN, view -> answer());
        main.postDelayed(() -> { if (ringing) over("Call ended"); }, rings);
    }

    /** Answered from the notification while this screen rings. One call at a time. */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (closing && !released && intent.hasExtra(EXTRA_PEER) && !isFinishing()) {
            // Called again while this still says goodbye: the next call gets a screen of its own.
            finish();
            startActivity(new Intent(intent).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            return;
        }
        if (ringing && intent.getBooleanExtra(EXTRA_ANSWER, false) && token.equals(intent.getStringExtra(EXTRA_TOKEN))) answer();
    }

    private void answer() {
        ringing = false;
        tell(MessengerSyncService.ACTION_JOINED_CALL);
        inCall();
    }

    /** {@link CallRingingService} tells the other person, for which the browser is left to it. */
    private void decline() {
        tell(MessengerSyncService.ACTION_DISMISS_CALL);
        leave();
    }

    /** Goes from a call that still rings: it can be answered from the notification, and is not declined. */
    private void leave() {
        ringing = false;
        closing = left = true;
        CallCarrier rings = browser;
        if (rings == null) { finish(); return; }
        rings.leave();
        // Later than that service ever closes it, in case it never ran.
        new Handler(Looper.getMainLooper()).postDelayed(() -> { if (current == null) rings.end(CallActivity::gone); }, 90_000);
        finish();
    }

    /** The ringing is the main process's, which also keeps account of missed calls. */
    private void tell(String action) { tell(this, action, token); }

    static void tell(Context context, String action, String token) {
        try {
            context.startService(new Intent(context, MessengerSyncService.class).setAction(action).putExtra(CallOpenActivity.EXTRA_TOKEN, token));
        } catch (RuntimeException notRunning) { /* Then nothing rings either. */ }
    }

    /** The other person gave up, or it was ignored: a screen that rings for that call goes. */
    static void ringOver(Context context, String token) {
        context.sendBroadcast(new Intent(ACTION_RING_OVER).setPackage(context.getPackageName()).putExtra(EXTRA_TOKEN, token));
    }

    /** The answered call is over, also where the page would stay in it alone. */
    static void callOver(Context context, String token) {
        context.sendBroadcast(new Intent(ACTION_RING_OVER).setPackage(context.getPackageName()).putExtra(EXTRA_TOKEN, token).putExtra(EXTRA_ANSWER, true));
    }

    /** Has the app's other screens show this call, or no longer. One that rings is theirs to show. */
    private void said() {
        if (current == this && !ringing) CallBar.tell(this, !closing && audio != null, named() ? name() : null, talkingFrom, group);
    }

    private void inCall() {
        stage.say("Connecting…");
        stage.waiting(true);
        stage.clearKeys();
        sound = stage.key(ChatHeaderIcon.Icon.SPEAKER, "Speaker", CallStage.KEY, view -> place());
        // Pictures of a group are not taken yet.
        camera = group ? null : stage.key(ChatHeaderIcon.Icon.VIDEO, "Camera", CallStage.KEY, view -> camera(!filming));
        mute = stage.key(ChatHeaderIcon.Icon.MIC_OFF, "Mute", CallStage.KEY, view -> {
            if (browser != null) browser.tap(muted ? CallPage.Tap.UNMUTE : CallPage.Tap.MUTE);
            stage.shown(mute, muted = !muted);
        });
        if (group) {
            stage.choosesPeople = this::people;
            read();
        }
        stage.key(ChatHeaderIcon.Icon.HANG_UP, "End call", CallStage.RED, view -> hangUp());
        if (has(Manifest.permission.RECORD_AUDIO) && (!wanted || has(Manifest.permission.CAMERA))) begin();
        else requestPermissions(wanted ? new String[]{Manifest.permission.RECORD_AUDIO, Manifest.permission.CAMERA}
                : new String[]{Manifest.permission.RECORD_AUDIO}, ASK_MICROPHONE);
    }

    private boolean has(String permission) { return checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED; }

    @Override public void onRequestPermissionsResult(int request, String[] names, int[] results) {
        if (closing) return;
        if (request == ASK_CAMERA && has(Manifest.permission.CAMERA)) camera(true);
        if (request != ASK_MICROPHONE || audio != null) return;
        // Without the camera it is a call all the same.
        if (has(Manifest.permission.RECORD_AUDIO)) begin(); else over("Allow the microphone to call");
    }

    private void begin() {
        if (!CallService.start(this, name(), 0)) { over("Couldn’t start the call"); return; }
        PowerManager power = getSystemService(PowerManager.class);
        if (power.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) {
            nearEar = power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "pigeon:call");
            nearEar.setReferenceCounted(false);
        }
        audio = new CallAudio(this, wanted, this::placed);
        audio.begin();
        said();
        if (browser == null && !browse()) return;
        browser.camera(wanted &= has(Manifest.permission.CAMERA));
        browser.answer();
    }

    private void camera(boolean on) {
        if (browser == null || closing) return;
        if (on && !has(Manifest.permission.CAMERA)) { requestPermissions(new String[]{Manifest.permission.CAMERA}, ASK_CAMERA); return; }
        if (on && !wanted) CallService.start(this, name(), talkingFrom);
        wanted = asked = on;
        browser.camera(on);
        browser.tap(on ? CallPage.Tap.CAMERA_ON : CallPage.Tap.CAMERA_OFF);
        stage.shown(camera, filming = on);
    }

    /** Gets the browser that the call goes through. It may have been opened when the call began to ring. */
    private boolean browse() {
        browser = CallCarrier.open(this, String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)), getIntent().getStringExtra(EXTRA_PEER), group,
                incoming, getIntent().getBooleanExtra(EXTRA_VIDEO, false) && !group);
        if (browser == null) { over("Couldn’t start the call"); return false; }
        browser.show(root, new CallCarrier.Listener() {
            @Override public void read(CallPage.Reading now) { if (!closing) seen(now); }
            @Override public void over(String why) { CallActivity.this.over(why); }
        });
        return !closing;
    }

    private void seen(CallPage.Reading now) {
        if (now.phase == CallPage.Phase.ENDED) { over(now.reason == null ? "Call ended" : now.reason); return; }
        if (now.phase == CallPage.Phase.TALKING && talkingSince == 0) {
            talkingSince = SystemClock.elapsedRealtime();
            stage.waiting(false);
            CallService.talking(this, name(), talkingFrom = System.currentTimeMillis());
            said();
        }
        // A page that opened without its camera can turn it on now.
        if (wanted && !asked && now.phase == CallPage.Phase.TALKING && !now.camera && now.cameraReady) { asked = true; browser.tap(CallPage.Tap.CAMERA_ON); }
        if (camera != null && (now.camera || now.cameraReady)) stage.shown(camera, filming = now.camera);
        pictures(now.theirs, now.mine);
        // The page has the last word on what is heard, whatever was tapped.
        if (now.phase != CallPage.Phase.OPENING) stage.shown(mute, muted = now.muted);
        // In a group one waits for as long as nobody else is there, and again once all have left.
        boolean alone = group && CallParty.alone(now.people);
        if (group) {
            boolean others = now.people != null && !Arrays.equals(now.people, guests);
            if (others) guests = now.people;
            // Someone was added to the group since.
            if (others && members != null && !CallParty.known(members, guests)) read();
            if (others || asking != (talkingSince != 0)) show();
            if (talkingSince != 0) stage.waiting(alone);
        }
        stage.say(now.cut ? "Reconnecting…" : now.phase == CallPage.Phase.TALKING ? alone ? CallParty.waits(now.people)
                : group ? CallParty.line(now.people, length()) : length()
                : now.phase == CallPage.Phase.OPENING || incoming ? "Connecting…" : "Calling…");
    }

    private String length() { return CallPage.length(SystemClock.elapsedRealtime() - talkingSince); }

    /** The saved group, which names who is in the call and can be rung for it. */
    private void read() {
        String account = String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)), thread = getIntent().getStringExtra(EXTRA_PEER);
        String inbox = new File(getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getAbsolutePath();
        reads.execute(() -> {
            ChatManageFlow.Chat chat;
            try { chat = ChatManageFlow.Chat.parse(NativeChatManager.infoNative(inbox, account, thread)); }
            catch (RuntimeException | LinkageError unreadable) { return; /* They stay without names. */ }
            main.post(() -> { if (!closing && chat != null) { members = chat; show(); } });
        });
    }

    /** Their saved picture. Where it is not read yet, null, and it is shown once it is. */
    private Bitmap face(String person) {
        if (looked.add(person) && !reads.isShutdown()) {
            AvatarDisk disk = new AvatarDisk(getCacheDir(), String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)));
            reads.execute(() -> {
                // As the group's messages keep it, or else as their own chat does.
                AvatarDisk.Entry saved = disk.last(NativeInboxAdapter.PERSON + person);
                if (saved == null) saved = disk.last(person);
                Bitmap found = saved == null ? null : BitmapFactory.decodeByteArray(saved.jpeg, 0, saved.jpeg.length);
                if (found == null) return;
                main.post(() -> {
                    if (closing) return;
                    faces.put(person, found);
                    if (list != null) list.refresh();
                    for (int i = 0; i < guests.length; i += 2) if (guests[i].equals(person)) { stage.crowd(CallParty.guests(guests, members), faces); return; }
                });
            });
        }
        return faces.get(person);
    }

    private boolean asking;
    /** The ring came without a name because of the app lock: nobody of the group is shown before the phone's check. */
    private boolean hidden;

    private void show() {
        // Only once it is on can others be rung for it.
        asking = talkingSince != 0;
        if (!hidden) for (int i = 0; i < guests.length; i += 2) face(guests[i]);
        stage.crowd(CallParty.guests(guests, hidden ? null : members), faces);
        String[] absent = absent();
        stage.asks(asking && members != null && members.members.size() > 1, hidden || absent.length == 0 ? null : () -> NativeCallLine.inviteNative(absent));
        if (list != null) list.show(CallParty.everyone(members, getIntent().getStringExtra(EXTRA_ACCOUNT), guests), absent);
    }

    /** Everyone of the group, in a sheet from the bottom edge. */
    private void people() {
        if (closing || opened != null) return;
        if (hidden) { LockGate.confirm(this, "Unlock Pigeon", this::unlocked); return; }
        list = new CallPeople(this, new CallPeople.Host() {
            @Override public Bitmap face(String person) { return CallActivity.this.face(person); }
            @Override public void ring(String[] people) { NativeCallLine.inviteNative(people); }
        });
        show();
        opened = AttachSheet.showWhole(this, Palette.DARK, getResources().getDisplayMetrics().density, list);
        FullScreen.underNavigation(opened.getWindow(), Palette.DARK);
        opened.setOnDismissListener(gone -> { opened = null; list = null; });
    }

    private void unlocked() {
        if (closing) return;
        hidden = false;
        show();
        people();
    }

    /** The phone's check, below Android 11. */
    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == LockGate.CONFIRM_REQUEST && result == RESULT_OK && hidden) unlocked();
    }

    private String[] absent() { return CallParty.absent(members, getIntent().getStringExtra(EXTRA_ACCOUNT), guests); }

    /** The page's pictures take the place of the paper, and the keys leave them alone after a while. */
    private void pictures(boolean theirs, boolean mine) {
        stage.flips(mine);
        if (pictures != (theirs || mine)) {
            pictures = theirs || mine;
            stage.pictures(pictures);
            if (audio != null) audio.aloud(pictures);
            if (pictures) getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            controls(true);
        }
        if (them != theirs) {
            them = theirs;
            controls(true);
        }
        browser.edges(stage.edge(true), stage.edge(false));
    }

    private void controls(boolean on) {
        stage.controls(on);
        main.removeCallbacks(hideKeys);
        if (browser != null) browser.edges(stage.edge(true), stage.edge(false));
        // They stay for someone who finds them by touch.
        android.view.accessibility.AccessibilityManager reader = getSystemService(android.view.accessibility.AccessibilityManager.class);
        if (on && them && !reader.isTouchExplorationEnabled()) main.postDelayed(hideKeys, KEYS_MS);
    }

    /** Ends the call from here: the page tells the other person, then goes. */
    void hangUp() {
        if (closing) return;
        over("Call ended");
    }

    private void over(String why) {
        if (closing) return;
        closing = true;
        ringing = false;
        said();
        if (choosing != null) choosing.dismiss();
        if (opened != null) opened.dismiss();
        if (browser != null) browser.stop();
        main.removeCallbacks(hideKeys);
        stage.pictures(false);
        stage.controls(true);
        stage.farewell(why);
        if (nearEar != null && nearEar.isHeld()) nearEar.release();
        main.postDelayed(this::finish, why.equals("Call ended") ? FAREWELL_MS : 2 * FAREWELL_MS);
    }

    /** The sound key: turns the speaker on and off, or offers all places once there is a headset too. */
    private void place() {
        if (audio == null || audio.now() == null) return;
        java.util.List<CallAudio.Place> places = audio.places();
        if (!CallAudio.headset(places.get(0))) {
            for (CallAudio.Place place : places) if (place != audio.now()) { audio.choose(place); return; }
            return;
        }
        java.util.List<CallStage.Choice> choices = new java.util.ArrayList<>();
        for (CallAudio.Place place : places)
            choices.add(new CallStage.Choice(icon(place), label(place), place.id == audio.now().id, () -> { if (audio != null && !closing) audio.choose(place); }));
        choosing = stage.choose(sound, choices);
    }

    /** The key shows where the call is heard. */
    private void placed() {
        if (choosing != null) choosing.dismiss();
        CallAudio.Place now = audio.now();
        boolean ear = now == null || now.kind == CallAudio.Kind.PHONE, one = now == null || !CallAudio.headset(audio.places().get(0));
        stage.name(sound, one ? ChatHeaderIcon.Icon.SPEAKER : icon(now), one ? "Speaker" : label(now));
        stage.shown(sound, !ear);
        if (nearEar == null) return;
        if (!ear || pictures) nearEar.release(); else if (!closing) nearEar.acquire();
    }

    private static ChatHeaderIcon.Icon icon(CallAudio.Place place) {
        switch (place.kind) {
            case BLUETOOTH: return ChatHeaderIcon.Icon.BLUETOOTH;
            case HEADSET: return ChatHeaderIcon.Icon.HEADSET;
            case SPEAKER: return ChatHeaderIcon.Icon.SPEAKER;
            default: return ChatHeaderIcon.Icon.PHONE;
        }
    }

    private static String label(CallAudio.Place place) {
        return place.kind == CallAudio.Kind.PHONE ? "Phone" : place.kind == CallAudio.Kind.SPEAKER ? "Speaker"
                : place.kind == CallAudio.Kind.HEADSET ? "Headset" : place.name.isEmpty() ? "Bluetooth" : place.name;
    }

    @Override public void onBackPressed() {
        if (ringing) leave(); else if (closing || browser == null) super.onBackPressed(); else moveTaskToBack(true);
    }

    @Override protected void onDestroy() {
        super.onDestroy();
        if (token != null) release();
    }

    /** Lets go of the call, once. */
    private void release() {
        if (released) return;
        released = closing = true;
        reads.shutdown();
        if (opened != null) opened.dismiss();
        if (!left) said();
        if (current == this) current = null;
        try { unregisterReceiver(asks); } catch (IllegalArgumentException never) { /* It was closed at once. */ }
        main.removeCallbacksAndMessages(null);
        try { unregisterReceiver(ringOver); } catch (IllegalArgumentException never) { /* It did not ring here. */ }
        if (nearEar != null && nearEar.isHeld()) nearEar.release();
        if (audio != null) audio.end();
        CallService.stop(this);
        // Without one the browser's data was not touched, and is not this process's to touch.
        if (left) return;
        if (browser == null) { if (CallCarrier.quiet()) gone(); } else browser.end(CallActivity::gone);
    }

    /** The process ends with its last call. */
    static void gone() {
        if (current != null) return;
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    // ---- the screen ---------------------------------------------------------------------------

    /** With app lock on, a ring comes without the caller's name: who it is stays hidden. */
    private boolean named() {
        String name = getIntent().getStringExtra(EXTRA_NAME);
        return name != null && !name.trim().isEmpty();
    }

    private String name() {
        return !named() ? incoming ? "Incoming call" : "Pigeon call" : getIntent().getStringExtra(EXTRA_NAME).trim();
    }

    private void draw() {
        android.view.GestureDetector taps = new android.view.GestureDetector(this, new android.view.GestureDetector.SimpleOnGestureListener() {
            @Override public boolean onSingleTapUp(android.view.MotionEvent up) {
                if (them && !closing && !(stage.controls() && stage.keyAt(up.getX(), up.getY()))) controls(!stage.controls());
                return false;
            }
        });
        root = new FrameLayout(this) {
            @Override public boolean dispatchTouchEvent(android.view.MotionEvent event) {
                taps.onTouchEvent(event);
                return super.dispatchTouchEvent(event);
            }
        };
        AvatarDisk.Entry saved = incoming && !named() ? null : new AvatarDisk(getCacheDir(), String.valueOf(getIntent().getStringExtra(EXTRA_ACCOUNT)))
                .last(String.valueOf(getIntent().getStringExtra(EXTRA_THREAD)));
        picture = saved == null ? null : BitmapFactory.decodeByteArray(saved.jpeg, 0, saved.jpeg.length);
        stage = new CallStage(this, name(), picture, group, () -> { if (browser != null) browser.flip(); });
        root.addView(stage, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(root);
    }

    /** A call from the other person of an encrypted chat. {@code name} is null where it may not be shown. */
    static Intent incoming(Context context, String account, String thread, String peer, String name, String token, long until, boolean video) {
        return intent(context, account, name == null ? null : thread, peer, name, video).putExtra(EXTRA_TOKEN, token)
                .putExtra(EXTRA_UNTIL, until).setData(android.net.Uri.fromParts("messengpui", "ringing/" + token, null))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
    }

    /** An ordinary group that rings here. */
    static Intent ringing(Context context, String account, String thread, String name, String token, long until, boolean video) {
        return incoming(context, account, thread, thread, name, token, until, video).putExtra(EXTRA_GROUP, true);
    }

    /** The voice call of a group, which is gone into or begun. */
    static Intent group(Context context, String account, String thread, String name) {
        return intent(context, account, thread, thread, name, false).putExtra(EXTRA_GROUP, true);
    }

    /** A call to the other person of an encrypted chat. */
    static Intent intent(Context context, String account, String thread, String peer, String name, boolean video) {
        return new Intent(context, CallActivity.class).putExtra(EXTRA_ACCOUNT, account).putExtra(EXTRA_THREAD, thread)
                .putExtra(EXTRA_PEER, peer).putExtra(EXTRA_NAME, name).putExtra(EXTRA_VIDEO, video);
    }
}
