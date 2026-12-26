package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.File;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The target for m.me, messenger.com, facebook.com/messages and fb-messenger links. Any app can start it, so it
 * reads only the address, as {@link IncomingLink} allows, and never an extra. A number of a chat saved for the
 * signed-in account opens that chat, and so does an {@code m.me} username that exactly one saved contact with a
 * chat has. Anything else says so and can go on to a browser. Nothing is looked up over the network, and
 * opening a link sends and fills in nothing. With app lock on, whether a chat is saved is not said before the
 * phone's check passed.
 *
 * <p>A group's invite link opens the saved group that has that link. Otherwise {@link JoinFlow} asks, and only
 * its button joins.
 */
public final class LinkActivity extends Activity {
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private Palette palette;
    private static final String SENT = "joinSent", SESSION = "joinSession", REQUEST = "joinRequest";

    private TextView line, browser, join, find;
    private Runnable finding;
    private IncomingLink link;
    private JoinFlow joining;
    /** A request this screen's earlier self sent, to be followed and not sent again. */
    private boolean sent;
    private long sentSession, sentRequest;
    /** The saved chats were asked, so a later unlock does not ask again. */
    private boolean asked;
    private final LockGate gate = new LockGate(this, () -> {}, this::resolve, this::finish);

    @Override protected void attachBaseContext(android.content.Context base) {
        super.attachBaseContext(base);
        DarkMode.attach(this, base);
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        palette = Palette.forUiMode(getResources().getConfiguration().uiMode);
        int pad = ScreenParts.dp(this, 24);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);
        line = ScreenParts.text(this, "Opening chat…", 16, palette.ink);
        line.setGravity(Gravity.CENTER);
        line.setPadding(pad, pad, pad, pad);
        root.addView(line);
        join = button(JoinFlow.BUTTON, () -> {
            if (joining != null && !gate.locked() && !MessengerSyncState.signingOut) joining.tap();
        });
        join.setVisibility(android.view.View.GONE);
        root.addView(join);
        find = button("Find in Pigeon", () -> {
            if (finding != null && !gate.locked() && !MessengerSyncState.signingOut) finding.run();
        });
        find.setVisibility(android.view.View.GONE);
        root.addView(find);
        browser = button("Open in browser", this::openBrowser);
        browser.setVisibility(android.view.View.GONE);
        root.addView(browser);
        root.addView(button("Close", this::finish));
        setContentView(root);
        sent = state != null && state.getBoolean(SENT);
        if (sent) {
            sentSession = state.getLong(SESSION);
            sentRequest = state.getLong(REQUEST);
        }
        Intent intent = getIntent();
        link = Intent.ACTION_VIEW.equals(intent.getAction()) ? IncomingLink.parse(intent.getDataString()) : null;
        resolve();
    }

    private TextView button(String label, Runnable click) {
        TextView view = ScreenParts.text(this, label, 16, palette.link);
        int pad = ScreenParts.dp(this, 12);
        view.setPadding(pad, pad, pad, pad);
        view.setMinHeight(ScreenParts.dp(this, 48));
        view.setGravity(Gravity.CENTER);
        view.setFocusable(true);
        view.setOnClickListener(v -> click.run());
        return view;
    }

    private void resolve() {
        if (link == null) {
            line.setText("This link can’t be opened in Pigeon.");
            return;
        }
        if (MessengerSyncState.signingOut) { finish(); return; }
        if (asked || gate.locked()) return;
        asked = true;
        if (link.thread == null && link.username == null && link.join == null && link.place == null) {
            missing(null, null);
            return;
        }
        MessengerSyncState.Snapshot running = MessengerSyncState.get();
        String live = running.phase == MessengerSyncState.Phase.RUNNING ? running.account : null;
        // An exported activity must respect Disconnect, even when a session is still saved.
        if (live == null && !SyncRestartReceiver.wanted(this)) {
            line.setText("Open Pigeon and connect, then open the link again.");
            return;
        }
        final android.content.Context app = getApplicationContext();
        final String number = link.thread, username = link.username, hash = link.join;
        worker.execute(() -> {
            String account = live != null ? live : savedAccount(app);
            String inbox = account == null ? null : new File(app.getNoBackupFilesDir(),
                    "web-inbox-" + account + ".sqlite").getAbsolutePath();
            String thread = account == null ? null
                    : link.place != null ? null
                    : hash != null ? groupOf(inbox, account, hash) : chat(inbox, account, number, username);
            // Whom to look for when there is no chat yet. A number is only known as a saved contact.
            String who = account == null || thread != null ? null
                    : username != null ? username : number != null ? contact(inbox, account, number) : null;
            main.post(() -> {
                if (isFinishing() || isDestroyed() || MessengerSyncState.signingOut) return;
                if (account == null) line.setText("Open Pigeon and sign in, then open the link again.");
                // The app may have locked while the saved chats were read.
                else if (gate.locked()) asked = false;
                // A request that already left is followed, even if its group is saved by now.
                else if (thread != null && !sent) open(account, thread);
                else if (link.place != null) show(account, link.place, null);
                else if (hash != null) askToJoin(account, hash);
                else missing(account, who);
            });
        });
    }

    /** The saved group of an invite link, or null. */
    private static String groupOf(String inbox, String account, String hash) {
        try {
            return NativeJoin.savedNative(inbox, account, hash);
        } catch (RuntimeException | LinkageError unreadable) {
            return null;
        }
    }

    private void askToJoin(String account, String hash) {
        joining = new JoinFlow(hash, new JoinFlow.Port() {
            @Override public long handle() {
                MessengerSyncState.Snapshot now = MessengerSyncState.get();
                return !MessengerSyncState.signingOut && account.equals(now.account) ? now.handle : 0;
            }

            @Override public boolean online() {
                return MessengerSyncState.get().canSend(NativeSendFlow.Kind.PLAIN);
            }

            @Override public boolean sendingAllowed() {
                return NativeSendSetting.allowed(NativeSendSetting.of(getSharedPreferences(
                        MessengerSyncService.PREFERENCES, MODE_PRIVATE)), account);
            }

            @Override public long join(long handle, String of) {
                try { return NativeJoin.joinNative(handle, of); }
                catch (RuntimeException | LinkageError unavailable) { return 0; }
            }

            @Override public String state(long handle, long request) {
                try { return NativeJoin.stateNative(handle, request); }
                catch (RuntimeException | LinkageError unavailable) { return "absent"; }
            }
        }, new NewMessageFlow.Timer() {
            @Override public long now() { return android.os.SystemClock.elapsedRealtime(); }
            @Override public void post(Runnable task, long delayMs) { main.postDelayed(task, delayMs); }
            @Override public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, new JoinFlow.Screen() {
            @Override public void show(String text, boolean canJoin, boolean inBrowser) {
                line.setText(text);
                join.setVisibility(canJoin ? android.view.View.VISIBLE : android.view.View.GONE);
                browser.setVisibility(inBrowser ? android.view.View.VISIBLE : android.view.View.GONE);
            }

            @Override public void open(String thread) {
                if (!isFinishing() && !isDestroyed() && !gate.locked()) LinkActivity.this.open(account, thread);
                else finish();
            }
        });
        if (sent) joining.restore(sentSession, sentRequest);
        else joining.ask();
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        boolean left = joining != null ? joining.sent() : sent;
        out.putBoolean(SENT, left);
        if (left) {
            out.putLong(SESSION, joining != null ? joining.session() : sentSession);
            out.putLong(REQUEST, joining != null ? joining.request() : sentRequest);
        }
    }

    private static String savedAccount(android.content.Context app) {
        try (NativeSessionStore.Candidate candidate = NativeSessionStore.forWebSession(app).readCandidate()) {
            return candidate == null ? null : candidate.accountId();
        } catch (NativeSessionStore.StoreException unreadable) {
            return null;
        }
    }

    /** The saved chat the link names, or null. A username is never guessed at: the store decides. */
    private static String chat(String inbox, String account, String number, String username) {
        try {
            String thread = number != null ? number : NativeInbox.usernameChatNative(inbox, account, username);
            return thread != null
                    && ChatManageFlow.Chat.parse(NativeChatManager.infoNative(inbox, account, thread)) != null
                    ? thread : null;
        } catch (RuntimeException | LinkageError unreadable) {
            return null;
        }
    }

    /** As a notification tap opens it. */
    private void open(String account, String thread) {
        startActivity(new Intent(this, WebSessionStatusActivity.class)
                .putExtra(WebSessionStatusActivity.EXTRA_THREAD, thread)
                .putExtra(WebSessionStatusActivity.EXTRA_ACCOUNT, account)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP
                        | Intent.FLAG_ACTIVITY_SINGLE_TOP));
        finish();
    }

    private static String contact(String inbox, String account, String number) {
        try {
            PersonPage person = PersonPage.parse(NativePeople.personNative(inbox, account, number));
            return person == null || person.name == null || person.name.trim().isEmpty()
                    ? null : person.name.trim();
        } catch (RuntimeException | LinkageError unreadable) {
            return null;
        }
    }

    /** One of the app's own screens. {@code find} is the name New message starts with, or null. */
    private void show(String account, IncomingLink.Place place, String find) {
        startActivity(new Intent(this, WebSessionStatusActivity.class)
                .putExtra(WebSessionStatusActivity.EXTRA_PLACE, place.name())
                .putExtra(WebSessionStatusActivity.EXTRA_FIND, find)
                .putExtra(WebSessionStatusActivity.EXTRA_CHATS, true)
                .putExtra(WebSessionStatusActivity.EXTRA_ACCOUNT, account)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP
                        | Intent.FLAG_ACTIVITY_SINGLE_TOP));
        finish();
    }

    /** @param who whom New message can look for, or null */
    private void missing(String account, String who) {
        line.setText(who == null ? "This chat can’t be found on this phone." : "You have no chat with " + who + " yet.");
        finding = who == null ? null : () -> show(account, IncomingLink.Place.NEW, who);
        find.setVisibility(who == null ? android.view.View.GONE : android.view.View.VISIBLE);
        browser.setVisibility(android.view.View.VISIBLE);
    }

    private void openBrowser() {
        // Chosen as if for a bare web address, so that this app is not offered its own link again.
        Intent view = new Intent(Intent.ACTION_VIEW, Uri.parse(link.web));
        view.setSelector(new Intent(Intent.ACTION_VIEW, Uri.fromParts("https", "", null))
                .addCategory(Intent.CATEGORY_BROWSABLE));
        try {
            startActivity(view.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            finish();
        } catch (RuntimeException unavailable) {
            line.setText("No browser is available.");
        }
    }

    @Override protected void onStart() {
        super.onStart();
        gate.start();
    }

    @Override protected void onResume() {
        super.onResume();
        gate.resume();
    }

    @Override protected void onStop() {
        gate.stop();
        super.onStop();
    }

    @SuppressWarnings("deprecation")
    @Override public void startActivityForResult(Intent intent, int request, Bundle options) {
        super.startActivityForResult(intent, request, options);
        gate.errand();
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        gate.result(request, result);
    }

    @Override protected void onDestroy() {
        if (joining != null) joining.close();
        gate.destroy();
        worker.shutdown();
        super.onDestroy();
    }
}
