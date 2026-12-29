package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Date;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

import org.messengpui.nativeapp.NativeInboxController.HistoryPosition;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Reply;
import org.messengpui.nativeapp.NativeInboxCompose.Error;
import static org.messengpui.nativeapp.NativeInboxController.Screen;
import static org.messengpui.nativeapp.NativeInboxController.State;
import static org.messengpui.nativeapp.NativeInboxController.ThreadList;

/** One view and one controller per explicit local account selection. */
final class NativeInboxView {
    /** Disappearing messages of the chat on screen. */
    interface Expiry {
        /** {@code thread} is on screen now, or null. {@code changed} runs when its line changes. */
        void show(String thread, Runnable changed);
        String line(String thread);
        /** The person saw the chat up to this message. */
        void seen(String thread, String messageId);
    }

    private Expiry expiry;

    /** A restored view may already show a chat. */
    void setExpiry(Expiry value) {
        expiry = value;
        if (value == null) return;
        value.show(sendThread, this::showBanner);
        showBanner();
    }

    interface Features {
        /** Everyone named for the row of notes and stories, or null while that row is off. */
        default List<Stories.Person> stories() { return null; }
        /** Whether more of them is on its way for the first time. */
        default boolean storiesComing() { return false; }
        /** The list is no longer in front: a tapped story that is still on its way does not open over what is. */
        default void storiesLeft() {}
        /** Opens the note of a person of the row; the own one can be written there. */
        default void openNote(Stories.Person person, java.util.function.Consumer<String> message) {}
        /** Opens the stories of a person of the row, else their note, else their chat. */
        default void openStory(Stories.Person person, List<Stories.Person> row, java.util.function.Consumer<String> message) {
            message.accept(person.id);
        }
        default ChatDrafts drafts() { return new ChatDrafts.Memory(); }
        /** Hands over the composer of this screen's chats, when there is one. */
        default void composer(NativeSendBar bar) {}
        /** Hands back who "@" can name in this chat: nobody unless it is a group. */
        default void mentionCandidates(String thread, java.util.function.Consumer<java.util.List<Mentions.Member>> ready) {}
        /** Whether the chat list offers "New message". */
        default boolean canCompose() { return false; }
        /** Shows the "New message" search and hands back the chat to open. */
        default void compose(java.util.function.Consumer<String> open) {}
        /** The same with a name to look for at once. */
        default void compose(String name, java.util.function.Consumer<String> open) { compose(open); }
        /** Whether the chat list has tabs: Chats, and a Menu with the folder lists and Settings. */
        default boolean hasSettings() { return false; }
        default void openSettings() {}
        /** Whether this chat has been deleted from the account since it was opened. */
        default boolean removed(String thread) { return false; }
        /**
         * Paints a conversation's or a person's picture on {@code view} when there is one, and leaves it as
         * it is otherwise. A null key means the view waits for none. See {@link NativeInboxAdapter#PERSON}.
         */
        void avatar(TextView view, String key);
        /**
         * Puts the conversation picture next to {@code title}, over whatever stands in for it there; a null
         * thread lets go of the title.
         */
        default void headerAvatar(TextView title, String thread) {}
        /** Hands over what opens the other person's page, for a chat with one person. */
        default void profile(String thread, java.util.function.Consumer<Runnable> open) {}
        /** Runs {@code yes} when this is the chat with yourself. */
        default void ownChat(String thread, Runnable yes) {}
        default void chatHeading(String thread, java.util.function.Consumer<String> ready) {}
        /** Hands over the chat that this one, opened before the server told of it, has become. */
        default void chatHome(String thread, java.util.function.Consumer<String> moved) {}
        default void invalidateAvatars() {}
        /** Encrypted chats are connected again. True when pictures that failed may now be had. */
        default boolean retryPictures() { return false; }
        /** Draws the composer's buttons. A button that reads as something else for now is passed as null. */
        default void styleComposer(TextView attach, TextView emojis, TextView mic, TextView send,
                boolean recording, boolean sendingText, boolean editing) {}
        /** Draws the arrow that the buttons left of the box fold behind. */
        default void styleFold(TextView arrow) {}
        /** The sticker that stood in the chat on its way is now the saved message {@code id}. */
        default void sentPicture(String thread, String id, android.graphics.drawable.Drawable picture) {}
        /** Draws the emoji key while it stands for the keyboard. */
        default void styleKeyboardKey(TextView key) {}
        /** What the emoji and sticker panel needs; without it the emoji button opens the pop-up. */
        default ComposerPanel.Host panelHost() { return null; }
        default void styleHeader(TextView back, TextView find, TextView call, TextView video, TextView menu) {}
        /** Draws the chat list's own button, when there is one. */
        default void styleListHeader(TextView compose) {}
        /** A tab's icon in one color, or null for none. */
        default android.graphics.drawable.Drawable tabIcon(TabRules.Tab tab, int color) { return null; }
        /** The icon of a row of the Menu page. */
        default android.graphics.drawable.Drawable menuIcon(SettingsRows.Row row) { return null; }
        /** The account's saved name, "" when none is saved. */
        default void ownName(java.util.function.Consumer<String> done) {}
        /** Paints the account's saved picture over the initial. Never asks the server for it. */
        default void ownAvatar(TextView view) {}
        /** The signed-in account, or null. */
        default String ownAccount() { return null; }
        /** The accounts of this phone, or null where there is only the one. */
        default AccountCarousel.Host accounts() { return null; }
        /** How many message requests are saved here, up to ten, read off the main thread. */
        default void requestsWaiting(java.util.function.IntConsumer done) {}
        /**
         * Fills {@code view} with an inline preview of the attachment and returns true, or returns false
         * and leaves it hidden when the row has none. {@code maxWidthPx} is the widest box wanted.
         */
        default boolean preview(ImageView view, NativeInbox.Message row, int maxWidthPx, long stamp) { return false; }
        default long mediaStamp(NativeInbox.Message row) { return 0; }
        /** This view shows no picture any more. */
        default void drop(ImageView view) {}
        /** The photos and videos of a message that holds several and nothing else, else none. */
        default List<NativeInbox.Message> pieces(NativeInbox.Message row) { return java.util.Collections.emptyList(); }
        /** Whether {@link #preview} left the picture in {@code view} for a tap, to spare the network. */
        default boolean waitsForTap(ImageView view) { return false; }
        /** The person asked for that picture: previewing the row again fetches it. */
        default void loadNow(NativeInbox.Message row) {}
        /** Whether older rows are asked for only once the reader is at the end of what is saved. */
        default boolean sparingData() { return false; }
        /** Whether a file is shown as a card with its name and size. */
        default boolean namesFiles() { return false; }
        /** What is known of a file or video now, or null; then {@code later} is told once it was read. */
        default MediaFacts.Fact fact(NativeInbox.Message row, java.util.function.Consumer<MediaFacts.Fact> later) {
            return null;
        }
        /** Whether voice messages and audio files play in their own bubble. */
        default boolean playsVoice() { return false; }
        /**
         * Shows {@code row}'s sound and playback on {@code view}, or lets go of the view when {@code row} is
         * null. TalkBack hears {@code said} before what it is, and {@code told} after it.
         */
        default void voiceBubble(VoiceBubble view, NativeInbox.Message row, String said, String told) {}
        /** The list of the chat was laid out or scrolled: what is on screen may move, the rest must not. */
        default void placed() {}
        /** The list is covered or away: nothing moves until it is placed again. */
        default void rest() {}
        /** The chat on screen was left, for the list or another chat. */
        default void leftChat() {}
        /** The open chat's messages were read again: what stopped being there must not go on. */
        default void historyChanged() {}
        /** Fills a card's picture view, or leaves it hidden when there is no picture to show. */
        default void cardPicture(ImageView view, NativeInbox.Message row) {}
        /** Hands the address of a tapped card to another app. */
        /**
         * Hands the card of a link on the main thread, twice when its picture comes later and never for a page
         * without one. Nothing is handed over once {@code wanted} says no.
         */
        default void linkCard(String link, java.util.function.BooleanSupplier wanted,
                java.util.function.Consumer<LinkDraft.Card> done) {}

        default void open(String url) {}
        /** Hands a shared place's coordinates to another app's map. */
        default void openMap(String geoUri) {}
        /** A button of a contact card: the number or address at {@code which}, or -1 to add the contact. */
        default void contact(ReadableContent.Contact contact, int which) {}
        /** The picture beside someone's message in {@code thread} was tapped. */
        default void person(View picture, String id, String name, String thread) {}
        /** Lists the texts an edited message had before. */
        default void earlierTexts(NativeInbox.Message row) {}
        default boolean reminders() { return false; }
        default void remind(NativeInbox.Message row) {}
        void openMedia(NativeInbox.Message row);
        /** Opens a page of all the pictures of a pile, in their order. */
        default void openSet(List<NativeInbox.Message> set) {}
        /** Opens someone else's view-once photo or video. */
        default void openOnce(NativeInbox.Message row) {}
        /** A card shown under an event line that carries a poll, or null for the line alone. */
        default View pollCard(String thread, String[] poll, PollChoice.Faces faces, int accent) { return null; }
        /** Names who voted for one option of a received poll. */
        default void pollVoters(Polls.Choice choice) {}
        default void showReactions(NativeInbox.Message row) {}
        /** What the media viewer asks before it offers Reply and React. */
        default void answers(java.util.function.Function<NativeInbox.Message, ViewerAnswer> answers) {}
        /**
         * Hands over the way to take back one's own reaction. It answers null where that cannot be done now,
         * and otherwise a press that says whether the removal was taken.
         */
        default void unreacts(java.util.function.Function<NativeInbox.Message, java.util.function.BooleanSupplier>
                remover) {}
        /** Pins or unpins one message for everyone in the chat, after a question. */
        default void pinMessage(NativeInbox.Message row, boolean pin) {}
        /** Whether an encrypted chat offers Pin or Unpin for this message now; asked when it is held. */
        default void sealedPin(NativeInbox.Message row, java.util.function.Consumer<Boolean> ready) {}
        /** Whether an emoticon becomes an emoji as it is typed. */
        default boolean emoticons() { return false; }
        /** The text with its web and mail addresses marked. */
        default CharSequence links(String text) { return text; }
        /**
         * Marks the street addresses in a message's text, now or when the phone has found them. Must not
         * change the view's size.
         */
        default void addresses(TextView message) {}
        /** Opens the address at this point of a message, or the menu of the person named there, if there is one. */
        default boolean openLink(TextView message, float x, float y) { return false; }
        /** Puts message text on the clipboard. */
        default void copy(String text) {}
        /** Whether the photo, video or file of this message can go on the clipboard. */
        default boolean canCopyFile(NativeInbox.Message row) { return false; }
        default void copyFile(NativeInbox.Message row) {}
        /** Offers message text to another app. */
        default void shareText(String text) {}
        /** Hands over the way to open a chat at one of its messages. */
        default void jumps(java.util.function.Consumer<NativeInbox.Message> showInChat) {}
        /** Whether a copy of this message can go to another chat. */
        default boolean canForward(NativeInbox.Message row) { return false; }
        default void forward(NativeInbox.Message row) {}
        default boolean supportsRemoval() { return false; }
        /** 1 removes for the account, 2 removes only from this device. */
        default void removalKind(String thread, java.util.function.IntConsumer ready) { ready.accept(0); }
        default void removeMessage(NativeInbox.Message row, boolean deviceOnly) {}
        void pick(String thread, NativeSendBar bar);
        /** The camera, or the photos to choose from, without the sheet between. */
        default void take(String thread, NativeSendBar bar, boolean gallery) {}
        default void styleTools(TextView camera, TextView gallery) {}
        /** The mic was tapped: start a voice message, which goes on by itself. The bar shows how it stands. */
        default void voice(String thread, NativeSendBar bar) {}
        /** Delete what is being or was recorded, if anything. */
        default void voiceDiscard() {}
        /** End the recording and keep it, to be heard before it is sent. */
        default void voiceStop() {}
        /** Play what was recorded, or pause it. */
        default void voicePlay() {}
        /** Send it, ending the recording first if it still runs. */
        default void voiceSend() {}
        /** The microphone is being held: start a recording that lasts until it is let go. False when none started. */
        default boolean voiceHold(String thread, NativeSendBar bar) { return false; }
        /**
         * Files from the keyboard or clipboard, or only {@code pictures}. True when taken: {@code release} then
         * runs after the copy.
         */
        default boolean pasted(String thread, NativeSendBar bar, java.util.List<android.net.Uri> from,
                boolean pictures, Runnable release) { return false; }
        /** Report just the visible head. The session checks the account, route and sharing switches. */
        default void viewed(String thread, String messageId) {}
        /**
         * Asks the server for messages before {@code shownMs}, or for older chats when {@code thread} is null.
         * See {@link NativeHistory} for the arguments and the answer.
         */
        default long askOlder(String thread, long shownMs) { return NativeHistory.UNAVAILABLE; }
        default long olderState(String thread) { return NativeHistory.UNAVAILABLE; }
        /** What is missing around a place further back in a chat. See {@link NativeHistory#aroundNative}. */
        default long[] around(String thread, long topMs, long atMs, long bottomMs) { return null; }
        /** Looks up one message that is not saved. See {@link NativeHistory#messageNative}. */
        default int findMessage(String thread, String id, boolean ask) { return NativeHistory.GONE; }
        /** Opens "Restore chat history", or null while the account has nothing to restore with a PIN here. */
        default Runnable restoring() { return null; }
        /** As the two above, for an encrypted chat, whose older messages are in the account's secure storage. */
        default long askSealed(String thread, long shownMs) { return NativeHistory.UNAVAILABLE; }
        default long sealedState(String thread) { return NativeHistory.UNAVAILABLE; }
        /** Whether the connection that brings new messages is up. */
        default boolean connected() { return false; }
        /** Short status under Chats while viewing a saved inbox without a live gateway. */
        default String connectionLine() { return ""; }
        /** Asks what becomes of a message that never left; {@code again} is null while it cannot be sent. */
        default void askUnsent(String words, Runnable again, Runnable delete) {}
        /** Ends the wait before a lost connection is tried again. False when nothing is waiting to. */
        default boolean reconnect() { return false; }
        /** The chats last opened from a search, newest first. */
        default List<String> recentSearches() { return Collections.emptyList(); }
        default void rememberSearch(String thread) {}
        /** A null {@code thread} forgets them all. */
        default void forgetSearch(String thread) {}
        /** One action of a chat row's menu, with the menu's own questions. */
        default void listAction(String thread, SwipeRow.Act act, boolean unread, Runnable refresh,
                Runnable search) {}
        /** How a screen these features put up opens a chat. */
        default void opens(java.util.function.Consumer<String> open) {}
        /** Whether unencrypted chats can also be searched on the server. */
        default boolean searchesServer() { return false; }
        /** Starts a server search of one chat, or of all when {@code thread} is empty, or returns 0 when the session cannot. See {@link NativeSearch}. */
        default long searchServer(String thread, String query) { return 0; }
        default String[] serverSearchResult(long search) { return new String[] {"failed", "0"}; }
        default boolean serverSearchMore(long search) { return false; }
        default void endServerSearch(long search) {}
        default boolean muted(String thread) { return false; }
        /** Who types in this chat, as {@link NativeWebSession#typingNative} answers. */
        default String[] typing(String thread) { return null; }
        /** The chats someone types in now, or null. */
        default String[] typingThreads() { return null; }
        /** Opens the emoji picker and hands back the one chosen. Nothing happens if the screen goes away first. */
        default void pickEmoji(java.util.function.Consumer<String> done) { }
        /** The chat is dimmed under a held message, or bright again: the space around it goes along. */
        default void dim(boolean on) {}
        /** The panel's search: hands back a chosen emoji. A sticker or GIF goes to the chat by itself. */
        default void search(String thread, NativeSendBar bar, long generation, java.util.function.Consumer<String> done) { pickEmoji(done); }
        default String quickEmoji(String thread) { return null; }
        int accent(String thread);
        /** The chat's theme in the screen's light or dark, or null for the usual look. Cheap: asked often. */
        default ThemeLook look(String thread) { return null; }
        /**
         * Has the system bars go along with the open chat's theme, or with the screen for null. {@code box} says
         * whether the message box is at the foot of the chat.
         */
        default void wear(ThemeLook look, boolean box) {}
        /**
         * Keeps what {@code screen} shows now over it while another page takes its place. What is returned lets
         * it go: the new page fades in, coming from the end side for 1, from the start side for -1. Null where
         * the phone's animations are off.
         */
        default Runnable leave(View screen, int from) { return null; }
        /** Has a message that just came to the foot of the chat rise into its place, with the rows before it. */
        default void arrive(ViewGroup rows, boolean own) {}
        /** Has rows glide from where they stood, so many pixels lower, or fade in where there is no number. */
        default void reorder(Map<View, Integer> rows) {}
        /** Draws the eye to something small that is new or says something else now. */
        default void pop(View view) {}
        /** Has a strip or a page come in. */
        default void appear(View view) {}
        /** Takes a view out of its parent at once, and lets the sight of it fade. */
        default void fadeOut(ViewGroup parent, View gone) { parent.removeView(gone); }
        /** Has the parts of the held message's screen come in: its shade, the reactions, the bar of actions. */
        default void rise(View shade, View pill, View panel) {}
        /** What lies behind the chat, or null for the plain screen. The same object while nothing changes. */
        default Drawable backdrop(String thread) { return null; }
        /**
         * Opens one chat's details screen. {@code refresh} runs after a change to the chat, and
         * {@code search} opens find in that conversation.
         */
        void details(String thread, Runnable refresh, Runnable search);
        /** The ground of an open chat was held: opens the choice of its theme. {@code refresh} runs after a change. */
        default void customize(String thread, Runnable refresh) {}
        /** Opens the short menu of a chat held in the list, from which the details screen opens too. */
        default void listMenu(String thread, boolean unread, Runnable refresh, Runnable search) {}
        /** Hands over that menu to show under the chat's preview, or null where there is no preview. */
        default void heldMenu(String thread, boolean unread, Runnable refresh, Runnable search,
                java.util.function.Consumer<ChatPreview.Menu> ready) { ready.accept(null); }
        /** Has the parts of a chat's preview come in: its shade, the card and the menu. */
        default void preview(View shade, View card, View menu) {}
        /** The preview closed and its chat was not opened: what is kept for an open chat can go. */
        default void previewed() {}
        /** A chat was just opened: a mark left on it on this device goes. */
        default void opened(String thread) {}
        /**
         * The running session has something new to say, such as a refused pin. {@code shown} reads the
         * chats on screen, or the open one.
         */
        default void statusMoved(java.util.function.Supplier<List<String>> shown) {}
        /** Whether the other person of this chat, or somebody in this group, is active now. */
        default boolean activeNow(String thread) { return false; }
        /** Whether this is a chat with one person, who is active now. */
        default boolean activePerson(String thread) { return activeNow(thread); }
        /** 0 while they are active, the minutes since when that is under an hour, else -1. */
        default int activeMinutes(String thread) { return activeNow(thread) ? 0 : -1; }
        /** "Active now", "Active 5 minutes ago", or empty. */
        default String lastActive(String thread) { return ""; }
        /** Adds what a chat held in requests or spam allows. {@code refresh} runs after a confirmed change. */
        default void heldActions(String thread, LinearLayout column, Runnable refresh) {}
        /** Fills the line above the composer of a restricted person\u2019s chat; leaves it empty for others. */
        default void restrictedLine(String thread, LinearLayout column, Runnable refresh) {}
        /** Opens Meta's Messenger on this chat for a call. This app never places one. */
        default void call(String thread, boolean video) {}
        void dispose();
        /** Implementation choice: the variant follows the system light or dark setting. */
        default Palette palette() { return Palette.LIGHT; }
    }
    private final Features features;
    private final Palette palette;
    /** What was last said aloud about someone typing, or null while nobody does. */
    private String announced;
    /** The history rows the features were last told about. */
    private List<NativeInbox.Message> heard;

    private final Context context;
    private final NativeInboxController controller;
    private final float density;
    private final Runnable onExit;
    private final boolean readOnly;
    /** The header with the line under it, which a theme colors whole. */
    private final LinearLayout topBar;
    private final ListStage stage;
    private int barGround;
    /** Lets the page before this one go, once the new one has something to show. */
    private Runnable entering;
    private final Runnable enter = this::enter;
    private final TextView back, heading, messages, latest, banner, submit, status, retry;
    private final TextView newer, match, more, find;
    private final LinearLayout header, editor;
    /** The app's mark and name, in the heading's place over the signed-in chat list. */
    private final LinearLayout brand;
    /** The heading over the status line, between the header's buttons. */
    private final LinearLayout titles;
    /** Offered while the chat list is filtered: search the text of all messages for the same words. */
    private final TextView searchMessages;
    /** Opens the unread chats. */
    private final TextView unreadOnly;
    private final EditText search;
    private final InboxList rows;
    private final NativeInboxAdapter adapter;
    private final LinearLayout composition;
    /** The local inbox's choices, and a server match that is not saved. A signed-in chat uses the overlay. */
    private final LinearLayout options;
    /** The whole screen; the overlay goes beside it. */
    private final LinearLayout screen;
    /** Whether there are tabs. Then the chats are {@link #chatsPage}, over the bar. */
    private final boolean tabbed;
    private final LinearLayout chatsPage;
    private final MainTabs tabs;
    /** The Menu page, built when it is first chosen. */
    private LinearLayout menuPage;
    private SettingsList menuList;
    private String ownName = "";
    /** The rows the tabs' numbers were last taken from, so that a redraw reads nothing. */
    private List<NativeInbox.Message> countedRows;
    /** The send bar's view, or null. It keeps its place, unseen, while a message is held. */
    private final View composerView;
    /** What a long press in a signed-in chat opened, or null. */
    private MessageOverlay overlay;
    /** The newest message when the overlay opened, and what the chat can forget of the held one. */
    private String heldNewest;
    private int heldRemoval, screenAccessibility;
    private boolean removalPending, composerCovered, heldSealedPin;
    /** Null unless the source supports sending. */
    private final NativeSendBar sendBar;
    private String baseBanner = "", sendThread, readOnlyLabel = NativeWebInbox.READ_ONLY_NOTICE;
    /** The chat with yourself, once known: nobody to call there. */
    private String ownThread;
    private TextView chatMenu, chatCall, chatVideo, compose;
    private NativeInbox.Message choosing;
    /** The match that is being fetched, to open its chat at it. */
    private NativeInbox.Message finding;
    private final Runnable findPoll = this::lookAgain;
    private static final long FIND_MS = 100;
    private long optionGeneration, optionRoute, headingGeneration;
    private final Runnable searchPause = this::searchPaused, searchPoll = this::pollServer;
    /** The server search this screen has open, so that it can be closed. */
    private long serverTicket;
    private boolean serverPolling;
    private boolean optionSend, confirmingUnsend;
    private String attemptedHead;
    private static final int NEWS_ROWS = 50;
    private String lastActionNotice = "";
    private Composer composer;
    private State displayed;
    private boolean disposed, updatingSearch;
    /** Whether the list is watched for bubbles that move, and what lies behind it. */
    private boolean following;
    private Drawable backdrop;
    /** The chat whose colors are on the screen, and its theme. */
    private String wearing;
    private ThemeLook worn;
    private ViewTreeObserver.OnPreDrawListener follow;
    /** A chat to open find in conversation in, once its saved messages are read. */
    private String pendingFind;
    /** What to look for there, or null to leave the box empty. */
    private String pendingWords;
    private final Runnable dayTurn = this::refreshTimes;
    private java.time.LocalDate timesDrawn;
    /** The signed-in chat's way to its newest message; null in the local inbox. */
    private LatestButton down;
    /** The open chat, the newest message seen at its bottom, and the window last lit. */
    private String placeThread, seenNewest, litWindow;
    /** The message a scroll is on its way to; a read meanwhile finishes it. */
    private String jumping;
    private boolean lit;
    private ValueAnimator fade;
    private final Runnable unlit = this::unlight;
    /** How long a message stays lit, the last part of it fading. */
    private static final int LIT_MS = 1500, FADE_MS = 500;
    /** How many rows ahead of the screen the signed-in inbox loads more. */
    private static final int AHEAD = 12;
    /** The last answer about older rows on the server, for the list on show. See {@link NativeHistory}. */
    private long older;
    /** Whether this list has asked, and whether an answer still has to be read from the device. */
    private boolean olderAsked, growing;
    /** The last answer about what is missing around a window, or null before it is asked. */
    private long[] around;

    /** The signed-in chat list's pull sign and recent searches; null in the local inbox. */
    private PullRefresh pull;
    private RecentPanel recents;
    /** The people active now, above the signed-in chat list. */
    private ActiveRow activeRow;
    private StoryRow storyRow;
    private List<Stories.Person> storyPeople = Collections.emptyList();
    /** The size of the chat's picture in the header. */
    static final int FACE_DP = 40;
    private TextView face;
    private PresenceDot headerDot;
    /** Whether the person is in the search box: it was tapped, and still has the focus. */
    private boolean searchInUse;

    /** The one chat of a bubble, or null. */
    private String only;

    /** Holds this screen to one chat: leaving it leaves the screen, never for the list. */
    void only(String thread) { only = thread; }

    /** This screen lost the window: what was typed is written for whichever screen opens the chat next. */
    void keepDraft() {
        flushDraft();
        if (!disposed && sendBar != null) sendBar.flushDraft();
    }

    /** This screen is in use again: a draft another screen took over is read afresh. */
    void reclaimDraft() {
        if (!disposed && sendBar != null) sendBar.reclaim();
    }

    NativeInboxView(Context context, LinearLayout root, NativeInboxController controller,
            float density, Runnable onExit) {
        this(context, root, controller, density, onExit, null);
    }

    NativeInboxView(Context context, LinearLayout root, NativeInboxController controller,
            float density, Runnable onExit, Features features) {
        this.features = features;
        if (features != null) {
            features.jumps(this::showInChat);
            features.unreacts(this::takeBack);
            features.opens(thread -> { if (!disposed && only == null) controller.openThread(thread); });
            features.answers(this::viewerAnswer);
        }
        this.palette = features == null ? Palette.LIGHT : features.palette();
        this.context = context;
        this.controller = controller;
        this.density = density;
        this.onExit = onExit;
        this.readOnly = controller.readOnly();
        this.screen = root;

        header = new LinearLayout(context);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setMinimumHeight(dp(64));
        header.setPadding(dp(4), 0, dp(4), 0);
        // A completed page can be waiting for its render without changing where Back goes.
        back = action(readOnly ? "‹ Status" : "‹ Chats", () -> { if (sameRoute(controller.state())) back(); });
        header.addView(back, new LinearLayout.LayoutParams(-2, -2));
        // In an open chat the name and picture are a button to the chat's details.
        heading = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() {
                return isClickable() ? "android.widget.Button" : super.getAccessibilityClassName();
            }
            @Override public CharSequence getContentDescription() {
                return isClickable() ? getText() + ", chat info" : super.getContentDescription();
            }
        };
        heading.setText(readOnly ? "Pigeon" : "Local inbox");
        heading.setTextColor(palette.ink);
        heading.setTextSize(22);
        ScreenParts.fromStart(heading);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        heading.setMaxLines(2);
        heading.setEllipsize(TextUtils.TruncateAt.END);
        heading.setPadding(0, 0, 0, 0);
        heading.setGravity(Gravity.CENTER_VERTICAL);
        titles = new LinearLayout(context);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.addView(heading, new LinearLayout.LayoutParams(-1, -2));
        brand = new LinearLayout(context);
        brand.setGravity(Gravity.CENTER_VERTICAL);
        brand.setVisibility(readOnly ? View.VISIBLE : View.GONE);
        if (readOnly) heading.setVisibility(View.GONE);
        PigeonView bird = new PigeonView(context, palette.dark);
        // Only for fun, so a screen reader hears the name alone.
        bird.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        bird.setOnClickListener(view -> bird.flap());
        brand.addView(bird, new LinearLayout.LayoutParams(dp(40), dp(44)));
        PigeonName name = new PigeonName(context, palette.dark);
        ScreenParts.heading(name);
        LinearLayout.LayoutParams named = new LinearLayout.LayoutParams(dp(80), dp(32));
        named.setMarginStart(dp(8));
        brand.addView(name, named);
        titles.addView(brand, new LinearLayout.LayoutParams(-1, -2));
        // The chat's picture stands beside both lines. Its name is what a screen reader hears.
        face = new TextView(context);
        face.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        face.setVisibility(View.GONE);
        face.setGravity(Gravity.CENTER_VERTICAL);
        header.addView(face, new LinearLayout.LayoutParams(-2, dp(48)));
        header.addView(titles, new LinearLayout.LayoutParams(0, -2, 1));
        messages = action("Messages", () -> {
            if (!sameRoute(controller.state()) || displayed.screen != Screen.THREADS) return;
            hideKeyboard();
            saveViewport();
            controller.showSearch();
        });
        messages.setContentDescription("Search all local messages");
        header.addView(messages, new LinearLayout.LayoutParams(-2, -2));
        latest = action("Latest", () -> {
            if (sameRoute(controller.state())) controller.showLatest();
        });
        latest.setContentDescription("Show latest messages in this conversation");
        header.addView(latest, new LinearLayout.LayoutParams(-2, -2));
        find = action("Find", this::findInConversation);
        find.setContentDescription("Find in conversation");
        header.addView(find, new LinearLayout.LayoutParams(-2, -2));
        if (features != null) {
            // Additive: two buttons that only ask Meta's Messenger to open on this chat.
            chatCall = action("Call", () -> callFromHeader(false));
            chatCall.setContentDescription("Audio call");
            chatCall.setVisibility(View.GONE);
            header.addView(chatCall, new LinearLayout.LayoutParams(-2, -2));
            chatVideo = action("Video", () -> callFromHeader(true));
            chatVideo.setContentDescription("Video call");
            chatVideo.setVisibility(View.GONE);
            header.addView(chatVideo, new LinearLayout.LayoutParams(-2, -2));
            TextView menu = action("•••", this::showChatDetails);
            menu.setContentDescription("Chat info");
            menu.setVisibility(View.GONE);
            header.addView(menu, new LinearLayout.LayoutParams(-2, -2));
            chatMenu = menu;
        }
        if (features != null && features.canCompose()) {
            compose = action("✎", () -> {
                if (!sameRoute(controller.state()) || displayed.screen != Screen.THREADS) return;
                hideKeyboard();
                saveViewport();
                features.compose(thread -> { if (!disposed) controller.openThread(thread); });
            });
            compose.setContentDescription("New message");
            compose.setVisibility(View.GONE);
            header.addView(compose, new LinearLayout.LayoutParams(-2, -2));
        }
        tabbed = readOnly && features != null && features.hasSettings();
        // With tabs the chats are one page among two, over the bar; without, they are the whole screen.
        LinearLayout page = root;
        if (tabbed) {
            page = new LinearLayout(context);
            page.setOrientation(LinearLayout.VERTICAL);
            root.addView(page, new LinearLayout.LayoutParams(-1, 0, 1));
        }
        chatsPage = page;
        LinearLayout bar = topBar = new LinearLayout(context);
        bar.setOrientation(LinearLayout.VERTICAL);
        bar.addView(header, new LinearLayout.LayoutParams(-1, -2));
        banner = label("", 12, palette.banner, false);
        ScreenParts.fromStart(banner);
        banner.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        // Under the name, where the buttons leave room to read it. With large text or a narrow screen the
        // line takes the bar's whole width instead: it says whether the chat is encrypted, so it is never cut.
        if (statusBesideName(context)) {
            banner.setPadding(0, dp(2), 0, 0);
            titles.addView(banner, new LinearLayout.LayoutParams(-1, -2));
        } else {
            banner.setPadding(dp(16), 0, dp(16), dp(8));
            bar.addView(banner, new LinearLayout.LayoutParams(-1, -2));
        }

        editor = new LinearLayout(context);
        editor.setGravity(Gravity.CENTER_VERTICAL);
        editor.setPadding(dp(16), dp(4), dp(16), dp(8));
        search = new EditText(context);
        search.setSingleLine(true);
        search.setSaveEnabled(false);
        search.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        search.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        search.setImeOptions(EditorInfo.IME_ACTION_SEARCH
                | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        search.setTextSize(16);
        search.setMinHeight(dp(48));
        search.setTextColor(palette.ink);
        search.setHintTextColor(palette.muted);
        GradientDrawable capsule = new GradientDrawable();
        capsule.setColor(palette.surface);
        capsule.setCornerRadius(dp(28));
        search.setBackground(capsule);
        search.setPadding(dp(16), dp(12), dp(16), dp(12));
        search.addTextChangedListener(NativeInputCallbacks.watcher(() -> {
            // A second keystroke may precede delivery of the first one's state.
            if (updatingSearch || !sameRoute(controller.state())) return;
            String text = search.getText().toString();
            if (displayed.screen == Screen.SEARCH) {
                controller.setMessageQuery(text);
                searchAfterPause(text);
            }
            else if (displayed.screen == Screen.THREADS) controller.setQuery(text);
            showRecents();
        }, null));
        search.setOnEditorActionListener((view, action, event) -> {
            if (action != EditorInfo.IME_ACTION_SEARCH
                    && (event == null || event.getKeyCode() != KeyEvent.KEYCODE_ENTER)) return false;
            if (event == null || event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) {
                submitQuery();
            }
            return true;
        });
        editor.addView(search, new LinearLayout.LayoutParams(0, -2, 1));
        submit = action("Search", this::submitQuery);
        editor.addView(submit, new LinearLayout.LayoutParams(-2, -2));
        // Beside the search box of the signed-in chat list only.
        unreadOnly = action("Unread", () -> {
            if (!sameRoute(controller.state()) || displayed.screen != Screen.THREADS
                    || displayed.list != ThreadList.CHATS) return;
            hideKeyboard();
            showList(ThreadList.UNREAD);
        });
        unreadOnly.setContentDescription("Show unread chats only");
        unreadOnly.setVisibility(View.GONE);
        editor.addView(unreadOnly, new LinearLayout.LayoutParams(-2, -2));
        LinearLayout searching = new LinearLayout(context);
        searching.setOrientation(LinearLayout.VERTICAL);
        searching.addView(editor, new LinearLayout.LayoutParams(-1, -2));
        searchMessages = action("", this::searchMessages);
        searchMessages.setGravity(Gravity.CENTER_VERTICAL);
        searchMessages.setMaxLines(2);
        searchMessages.setEllipsize(TextUtils.TruncateAt.END);
        searchMessages.setPadding(dp(16), dp(12), dp(16), dp(12));
        searchMessages.setVisibility(View.GONE);
        searching.addView(searchMessages, new LinearLayout.LayoutParams(-1, -2));
        if (readOnly && features != null) {
            activeRow = new ActiveRow(context, palette, density, this::openPerson, features::avatar);
            searching.addView(activeRow.view, new LinearLayout.LayoutParams(-1, -2));
            storyRow = new StoryRow(context, palette, density, person -> {
                if (!current() || displayed.screen != Screen.THREADS) return;
                hideKeyboard();
                features.openStory(person, storyPeople, this::openPerson);
            }, person -> {
                if (!current() || displayed.screen != Screen.THREADS) return;
                hideKeyboard();
                features.openNote(person, this::openPerson);
            }, features::avatar);
            searching.addView(storyRow.view, new LinearLayout.LayoutParams(-1, -2));
        }
        status = label("", 14, palette.muted, false);
        status.setPadding(dp(16), dp(8), dp(16), dp(8));
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        retry = action("Retry", this::retryOrRefresh);
        retry.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);

        rows = new InboxList(context);
        rows.setDivider(null);
        rows.setItemsCanFocus(true);
        // The newest message keeps clear of the message box, and the last chat of the tabs.
        rows.setPadding(0, 0, 0, dp(8));
        rows.setClipToPadding(false);
        adapter = new NativeInboxAdapter(context, density, message -> {
            if (!current() || displayed.screen == Screen.HISTORY) return;
            hideKeyboard();
            if (message.serverMatch == NativeInbox.Message.MATCH_ELSEWHERE) {
                find(message);
                return;
            }
            stopFinding();
            saveViewport();
            rememberIfSearched(message.threadId);
            if (message.serverMatch == NativeInbox.Message.MATCH_CHAT) {
                pendingFind = message.threadId;
                pendingWords = displayed.messageQuery;
            }
            if (displayed.screen == Screen.SEARCH) controller.openResult(message);
            else controller.openChat(message);
        }, item -> {
            if (composer != null) composer.confirmRemoval(item);
        }, this::showOptions, this::openReply);
        if (readOnly) adapter.showWebThreads(controller::fromOwner, controller::isOwner);
        adapter.features = features;
        if (readOnly && features != null) {
            adapter.listActions((row, act) -> {
                if (!current() || displayed.screen != Screen.THREADS) return;
                hideKeyboard();
                String thread = row.threadId;
                features.listAction(thread, act, row.unread > 0 || row.marked, chatRefresh(thread),
                        () -> searchIn(thread));
            });
            adapter.doubleTaps(message -> reactionGeneration(message) >= 0, this::heart);
        }
        adapter.palette = palette;
        adapter.accent = palette.outgoing;
        rows.setAdapter(adapter);
        follow = () -> {
            adapter.follow(rows);
            return true;
        };
        if (readOnly) {
            FrameLayout area = new FrameLayout(context);
            area.addView(rows, new FrameLayout.LayoutParams(-1, -1));
            down = new LatestButton(context, palette);
            down.setOnClickListener(view -> toLatest());
            FrameLayout.LayoutParams corner = new FrameLayout.LayoutParams(dp(LatestButton.SIZE_DP),
                    dp(LatestButton.SIZE_DP), Gravity.BOTTOM | Gravity.END);
            corner.bottomMargin = dp(8);
            corner.setMarginEnd(dp(8));
            area.addView(down, corner);
            stage = new ListStage(context, area, rows, rows);
            if (features != null) addListGestures(area);
        } else stage = new ListStage(context, rows, rows, rows);
        stage.head().addView(bar, new LinearLayout.LayoutParams(-1, -2));
        stage.head().addView(searching, new LinearLayout.LayoutParams(-1, -2));
        stage.head().addView(status);
        stage.head().addView(retry, new LinearLayout.LayoutParams(-1, -2));
        page.addView(stage, new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout footer = new LinearLayout(context);
        footer.setGravity(Gravity.CENTER_VERTICAL);
        newer = action("Load newer", this::loadNewer);
        match = action("Return to match", this::returnToMatch);
        more = action("Load older", this::loadMore);
        for (TextView button : new TextView[]{more, match, newer}) {
            button.setPadding(dp(4), dp(16), dp(4), dp(16));
            footer.addView(button, new LinearLayout.LayoutParams(0, -2, 1));
        }
        page.addView(footer, new LinearLayout.LayoutParams(-1, -2));
        composition = new LinearLayout(context);
        composition.setOrientation(LinearLayout.VERTICAL);
        composition.setVisibility(View.GONE);
        page.addView(composition, new LinearLayout.LayoutParams(-1, -2));
        NativeSendFlow.Sender sender = controller.sender();
        adapter.onUnsent(this::chooseUnsent);
        adapter.onResize(change -> {
            boolean follow = rows.atEnd();
            change.run();
            if (follow) rows.followEnd();
        });
        if (features != null && sender != null) adapter.showDrafts(features.drafts(), sender::allowed);
        int beforeBar = page.getChildCount();
        sendBar = sender == null ? null : new NativeSendBar(context, page, density, sender, () -> {
            wearBars();
            showBanner();
            showWaiting();
        }, features);
        composerView = sendBar == null ? null : page.getChildAt(beforeBar);
        if (sendBar != null && features != null) features.composer(sendBar);
        if (sendBar != null) sendBar.over(rows);
        if (sendBar != null) {
            sendBar.onHeldChange(this::chatChanged);
            sendBar.namesAuthors(this::repliedTo);
            if (readOnly) sendBar.onSent(this::toNewest);
        }
        if (readOnly && sendBar != null) adapter.swipeReplies(this::replyGeneration, message -> {
            if (replyGeneration(message) >= 0) sendBar.startReply(message);
        });
        options = new LinearLayout(context);
        options.setOrientation(LinearLayout.VERTICAL);
        options.setVisibility(View.GONE);
        page.addView(options, new LinearLayout.LayoutParams(-1, -2));
        if (readOnly) {
            rows.watchEdges(this::loadAhead);
            rows.watchPlace(() -> {
                placeButton();
                if (features != null) features.placed();
            }, () -> jumping = null);
            rows.watchCover(features == null ? null : features::rest);
            if (features != null) rows.watchGround(this::customize);
        }
        if (tabbed) {
            tabs = new MainTabs(context, palette, features::tabIcon, this::pressTab);
            root.addView(tabs.view, new LinearLayout.LayoutParams(-1, -2));
        } else tabs = null;
        controller.setListener(this::render);
        render(controller.state());
        refreshTimes();
    }

    /**
     * Redraws the times in the chat list and over messages, which change with the day, and waits for the next one. Also
     * for a resumed screen: the wait does not count time asleep.
     */
    void refreshTimes() {
        if (disposed || !readOnly) return;
        adapter.forgetRowTimes();
        java.time.LocalDate today = java.time.LocalDate.now();
        // A conversation's headings change only with the day.
        if (displayed != null && (displayed.screen == Screen.THREADS
                || displayed.screen == Screen.HISTORY && !today.equals(timesDrawn))) adapter.notifyDataSetChanged();
        timesDrawn = today;
        header.removeCallbacks(dayTurn);
        header.postDelayed(dayTurn, RowTime.untilNextDay(System.currentTimeMillis(), java.time.ZoneId.systemDefault()));
    }

    private void showChatDetails() {
        if (displayed == null || !current() || displayed.screen != Screen.HISTORY) return;
        hideKeyboard();
        openDetails(displayed.selectedThreadId);
    }

    /** The ground of the open chat was held. */
    private void customize() {
        if (displayed == null || !current() || displayed.screen != Screen.HISTORY) return;
        hideKeyboard();
        features.customize(displayed.selectedThreadId, chatRefresh(displayed.selectedThreadId));
    }

    /** The details screen of one chat, also to bring it back after a rotation. */
    void openDetails(String thread) {
        if (disposed || features == null || thread == null) return;
        features.details(thread, chatRefresh(thread), () -> searchIn(thread));
    }

    /** What runs after a change made from a chat's details or its menu in the list. */
    private Runnable chatRefresh(String thread) {
        return () -> {
            if (!current()) return;
            if (displayed.screen != Screen.THREADS) chatChanged(thread);
            else if (features.removed(thread)) controller.refreshThreads();
            else adapter.notifyDataSetChanged();
        };
    }

    /** Find in conversation, from the details screen: the chat opens first if it is not on screen. */
    private void searchIn(String thread) {
        if (disposed || displayed == null) return;
        pendingFind = thread;
        pendingWords = null;
        if (displayed.screen == Screen.HISTORY && thread.equals(displayed.selectedThreadId)
                && displayed.selectedMessageId == null && displayed.searchThreadId == null) findWhenLoaded();
        else controller.openThread(thread);
    }

    private void findWhenLoaded() {
        if (pendingFind == null || !current()) return;
        NativeInboxController.Pane pane = displayed.history;
        if (displayed.screen != Screen.HISTORY || !pendingFind.equals(displayed.selectedThreadId)
                || displayed.selectedMessageId != null || displayed.searchThreadId != null
                || pane.error != NativeInbox.Error.NONE) {
            pendingFind = null;
            return;
        }
        if (displayed.loading || !pane.loaded) return;
        pendingFind = null;
        if (pane.rows.isEmpty()) {
            lastActionNotice = "No messages to search yet.";
            showNotice();
            return;
        }
        String words = pendingWords;
        findInConversation();
        if (words == null || controller.state().screen != Screen.SEARCH) return;
        controller.setMessageQuery(words);
        controller.submitSearch();
        askServer();
    }

    /** The row under the filtered chat list: the same words, in the text of all messages. */
    private void searchMessages() {
        State state = controller.state();
        if (!sameRoute(state) || displayed.screen != Screen.THREADS || displayed.list != ThreadList.CHATS) return;
        String text = search.getText().toString();
        if (!NativeInboxController.hasQueryText(text)) return;
        hideKeyboard();
        saveViewport();
        controller.showSearch();
        controller.setMessageQuery(text);
        controller.submitSearch();
        askServer();
    }

    /** Something was changed about the open chat: redraw it, or leave it once it has been deleted. */
    private void chatChanged(String thread) {
        if (!current() || displayed.screen != Screen.HISTORY || !thread.equals(displayed.selectedThreadId)) return;
        if (features.removed(thread)) {
            controller.showThreads();
            controller.refreshThreads();
            return;
        }
        if (sendBar != null) sendBar.refreshHeld();
        applyTheme(thread);
        showBanner();
    }

    private void hideKeyboard() {
        if (sendBar != null) sendBar.hideKeyboard();
        EditText field = composer == null ? search : composer.input;
        if (!field.hasFocus()) return;
        InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
        if (keyboard != null) keyboard.hideSoftInputFromWindow(field.getWindowToken(), 0);
        field.clearFocus();
    }

    private void submitQuery() {
        if (!sameRoute(controller.state()) || displayed.screen == Screen.HISTORY) return;
        if (displayed.screen == Screen.SEARCH) {
            if (!NativeInboxController.hasQueryText(controller.state().messageQuery)) return;
            controller.submitSearch();
            askServer();
        }
        hideKeyboard();
    }

    /** What is saved here is searched with every letter; the server is asked after a pause. */
    private void searchAfterPause(String text) {
        search.removeCallbacks(searchPause);
        if (readOnly) controller.submitSearch();
        if (serverSearchable(controller.state()) && ServerSearch.wanted(text) != null) {
            search.postDelayed(searchPause, ServerSearch.PAUSE_MS);
        }
    }

    private void searchPaused() {
        State state = controller.state();
        if (!serverSearchable(state)) return;
        if (!state.submitted) controller.submitSearch();
        askServer();
    }

    /** Every search but that of an encrypted chat. Rust checks the chat again before anything leaves. */
    private boolean serverSearchable(State state) {
        if (disposed || features == null || !features.searchesServer() || state.screen != Screen.SEARCH) return false;
        if (state.searchThreadId == null) return true;
        for (NativeInbox.Message row : state.threads.rows) {
            if (row.threadId.equals(state.searchThreadId)) return !row.encrypted;
        }
        return true;
    }

    /** One request for the text on show, unless it is already answered or on its way. */
    private void askServer() {
        search.removeCallbacks(searchPause);
        State state = controller.state();
        if (!serverSearchable(state)) return;
        String query = ServerSearch.wanted(state.messageQuery);
        if (query == null) return;
        String thread = state.searchThreadId == null ? "" : state.searchThreadId;
        ServerSearch current = state.server;
        if (current != null && current.covers(thread, query)) {
            rereadServer(current);
            return;
        }
        if (current != null && current.query.equals(query) && current.canRetryPage()
                && features.serverSearchMore(current.ticket)) {
            controller.serverUpdated(current, current.loading());
            pollLater();
            return;
        }
        long ticket = features.searchServer(thread, query);
        // Offline: keep what earlier pages brought.
        if (ticket == 0 && current != null && current.query.equals(query) && current.canRetryPage()) return;
        if (!controller.serverStarted(ServerSearch.started(thread, query, ticket))) {
            features.endServerSearch(ticket);
        }
    }

    private void pollLater() {
        if (serverPolling) return;
        serverPolling = true;
        status.postDelayed(searchPoll, ServerSearch.POLL_MS);
    }

    private void pollServer() {
        serverPolling = false;
        if (disposed) return;
        ServerSearch current = controller.state().server;
        if (current == null || current.status != ServerSearch.Status.PENDING) return;
        String[] result = features.serverSearchResult(current.ticket);
        if (result == null) pollLater();
        else controller.serverUpdated(current, current.answered(current.ticket, result));
    }

    /** Looks at a finished search again, without a request: an unsent message takes its match with it. */
    private void rereadServer(ServerSearch current) {
        if (current == null || current.ticket == 0 || current.status == ServerSearch.Status.PENDING) return;
        String[] result = features.serverSearchResult(current.ticket);
        controller.serverUpdated(current, current.reread(current.ticket, result));
    }

    private void moreFromServer() {
        ServerSearch current = displayed.server;
        if (current == null || !current.canLoadMore()) return;
        boolean asked = features.serverSearchMore(current.ticket);
        controller.serverUpdated(current, asked ? current.loading() : current.failed());
        if (asked) pollLater();
    }

    /** Opens the chat at a match. One from before the saved history is fetched first, and its row says so. */
    private void find(NativeInbox.Message match) {
        if (finding != null && finding.id.equals(match.id)) return;
        finding = match;
        if (!lastActionNotice.isEmpty()) {
            lastActionNotice = "";
            showNotice();
        }
        findingNow(features.findMessage(match.threadId, match.id, true));
    }

    private void lookAgain() {
        if (finding != null && !disposed)
            findingNow(features.findMessage(finding.threadId, finding.id, false));
    }

    private void findingNow(int found) {
        if (found == NativeHistory.FINDING) {
            adapter.opening(finding.id);
            status.postDelayed(findPoll, FIND_MS);
            return;
        }
        NativeInbox.Message match = finding;
        stopFinding();
        if (found == NativeHistory.FOUND) {
            openMatch(match);
            return;
        }
        lastActionNotice = "Couldn\u2019t open this message. Tap it to try again.";
        showNotice();
    }

    private void stopFinding() {
        if (finding == null) return;
        finding = null;
        status.removeCallbacks(findPoll);
        adapter.opening(null);
    }

    private void openMatch(NativeInbox.Message match) {
        saveViewport();
        rememberIfSearched(match.threadId);
        controller.openResult(match);
    }

    private boolean current() {
        return !disposed && displayed == controller.state();
    }

    private boolean sameRoute(State state) {
        return !disposed && !state.closed && displayed != null && displayed.binding == state.binding
                && displayed.screen == state.screen
                && displayed.list == state.list
                && displayed.viewingReply == state.viewingReply
                && Objects.equals(displayed.searchThreadId, state.searchThreadId)
                && Objects.equals(displayed.selectedThreadId, state.selectedThreadId)
                && Objects.equals(displayed.selectedMessageId, state.selectedMessageId);
    }

    private static String query(State state) {
        return state.screen == Screen.SEARCH ? state.messageQuery
                : state.screen == Screen.THREADS && state.list == ThreadList.CHATS ? state.query : "";
    }

    private void render(State state) {
        if (disposed || state.closed || state != controller.state() || state == displayed) return;
        boolean history = state.screen == Screen.HISTORY;
        if (preview != null) {
            if (state.screen != Screen.THREADS) closePreview(!history);
            else if (state.active().rows != displayed.active().rows) refreshPreview();
        }
        boolean searching = state.screen == Screen.SEARCH;
        boolean routeChanged = !sameRoute(state);
        boolean changed = routeChanged || !query(displayed).equals(query(state));
        NativeInboxController.Pane pane = state.active();
        // The overlay stays over a read in progress, and over new rows that change nothing about its message.
        NativeInbox.Message kept = overlay == null || changed || state.savingActivity ? null
                : displayed.active().rows == pane.rows ? choosing : heldAgain(pane.rows);
        boolean unreadWindow = history && state.selectedMessageId != null && pane.error != NativeInbox.Error.NONE;
        if (unreadWindow || kept == null && (changed || state.loading || state.savingActivity
                || displayed.active().rows != pane.rows)) {
            dismissOptions();
            kept = null;
        }
        if (changed) {
            stopFinding();
            attemptedHead = null;
            lastActionNotice = "";
        } else if (state.activityVersion != displayed.activityVersion) {
            switch (state.activityStatus) {
                case NativeInboxActivity.OK: lastActionNotice = ""; break;
                case NativeInboxActivity.CONFLICT:
                    lastActionNotice = "Your choice changed elsewhere. Showing the saved choice.";
                    break;
                case NativeInboxActivity.STALE:
                    lastActionNotice = "A newer message arrived. Refresh before changing read status.";
                    break;
                default: lastActionNotice = "Couldn’t save this choice on this device. Try again.";
            }
        }
        // The signed-in inbox follows its rows by ID through every read. A reader at the
        // newest row stays there, anyone else keeps the row they are looking at.
        String newestBefore = displayed == null || displayed.active().rows.isEmpty() ? null
                : displayed.active().rows.get(0).id;
        boolean follow = readOnly && !changed && displayed.active().loaded && pane.loaded
                && displayed.active().rows != pane.rows && adapter.getCount() > 0;
        boolean newest = follow && !searching && state.selectedMessageId == null && atNewest();
        int heldPosition = rows.visiblePosition(), heldTop = rows.visibleTop();
        List<String> heldKeys = follow ? adapter.keys(heldPosition) : Collections.emptyList();
        boolean reset = !follow && !changed && pane.generation != displayed.active().generation
                && (history || !atNewest());
        // Older pages insert before the visible history. Newer context appends below
        // the match. Both keep the row the reader is looking at when the read ends.
        if (!follow && !changed && !reset && history && displayed.history.loaded
                && pane.rows.size() > displayed.history.rows.size()) {
            int older = pane.rows.size() - displayed.history.rows.size()
                    - (pane.newerCount - displayed.history.newerCount);
            rows.restorePosition(rows.visiblePosition() + older, rows.visibleTop());
        }
        leave(displayed, state);
        displayed = state;
        if (changed) {
            olderAsked = growing = false;
            older = NativeHistory.UNAVAILABLE;
            around = null;
        } else if (follow && (older & 7) == NativeHistory.UNAVAILABLE) {
            olderAsked = false; // The first rows can be what the server continues from.
        }
        showAction(find, history && state.searchThreadId == null && state.selectedMessageId == null
                && pane.loaded && !pane.rows.isEmpty());
        // Chat info has "Search", as in Messenger, which leaves the name its room here.
        if (chatMenu != null) find.setVisibility(View.GONE);
        if (routeChanged) {
            rows.letGo();
            boolean scoped = searching && state.searchThreadId != null;
            // The thread screen is showing Message requests, Spam, Archived or the unread chats.
            boolean folder = state.screen == Screen.THREADS && state.list != ThreadList.CHATS;
            boolean chats = state.screen == Screen.THREADS && !folder;
            String opened = history ? state.selectedThreadId : null;
            if (!Objects.equals(opened, placeThread)) {
                placeThread = opened;
                seenNewest = litWindow = null;
                unlight();
            }
            rows.setStackFromBottom(history);
            editor.setVisibility(history || folder ? View.GONE : View.VISIBLE);
            search.setVisibility(history || folder ? View.GONE : View.VISIBLE);
            if (chatMenu != null) {
                chatMenu.setVisibility(history ? View.VISIBLE : View.GONE);
                boolean callable = history && !state.selectedThreadId.equals(ownThread);
                chatCall.setVisibility(callable ? View.VISIBLE : View.GONE);
                chatVideo.setVisibility(callable ? View.VISIBLE : View.GONE);
                if (callable) {
                    String asked = state.selectedThreadId;
                    features.ownChat(asked, () -> {
                        ownThread = asked;
                        if (disposed || displayed.screen != Screen.HISTORY || !asked.equals(displayed.selectedThreadId)) return;
                        chatCall.setVisibility(View.GONE);
                        chatVideo.setVisibility(View.GONE);
                    });
                }
            }
            heading.setTextSize(history || scoped ? 16 : 22);
            heading.setMaxLines(history && features != null ? 1 : 2);
            NativeInbox.Message thread = readOnly && (history || scoped) ? threadRow(state) : null;
            String chatTitle = thread != null ? NativeWebInbox.title(thread)
                    : scoped ? state.searchThreadId : state.selectedThreadId;
            readOnlyLabel = thread != null && thread.encrypted ? "End-to-end encrypted · Read-only"
                    : NativeWebInbox.READ_ONLY_NOTICE;
            heading.setText(scoped || history ? chatTitle : searching ? "Messages"
                    : folder ? state.list.title : readOnly ? "Pigeon" : "Local inbox");
            heading.setVisibility(chats && readOnly ? View.GONE : View.VISIBLE);
            brand.setVisibility(chats && readOnly ? View.VISIBLE : View.GONE);
            showHeaderPicture(history && !scoped ? state.selectedThreadId : null);
            ++headingGeneration;
            if (readOnly && (history || scoped)) refreshHeading();
            // The signed-in list searches messages from its search box; Menu leads to Settings and the status.
            showAction(messages, chats && !readOnly);
            showAction(unreadOnly, chats && readOnly);
            if (compose != null) showAction(compose, chats);
            boolean root = tabbed && chats;
            back.setVisibility(root ? View.GONE : View.VISIBLE);
            titles.setPaddingRelative(dp(root ? 12 : 4), 0, dp(8), 0);
            boolean opens = features != null && history && !scoped;
            heading.setOnClickListener(opens ? view -> showChatDetails() : null);
            heading.setClickable(opens);
            face.setOnClickListener(opens ? view -> showChatDetails() : null);
            face.setClickable(opens);
            heading.setFocusable(opens);
            showAction(latest, !readOnly && state.selectedMessageId != null && !state.viewingReply);
            match.setText(state.viewingReply ? "Show original" : "Return to match");
            back.setText(scoped || state.viewingReply ? "‹ Chat" : state.returnToSearch ? "‹ Results"
                    : history || searching ? "‹ Inbox" : folder ? "‹ Chats" : readOnly ? "‹ Status" : "‹ Chats");
            back.setContentDescription(scoped || state.viewingReply ? "Back to conversation"
                    : state.returnToSearch ? "Back to message results"
                    : history && state.list != ThreadList.CHATS ? "Back to " + state.list.title
                    : history || searching ? "Back to inbox threads" : folder ? "Back to Chats"
                    : readOnly ? "Back to connection status" : "Back to local chats");
            if (features != null) applyTheme(history ? state.selectedThreadId : null);
            search.setHint(scoped ? "Find in conversation" : searching ? "Search all messages" : readOnly ? "Search chats" : "Filter loaded threads");
            search.setContentDescription(scoped ? "Find received messages in this conversation"
                    : searching ? "Search all local message text"
                    : readOnly ? "Search saved chats by name, participant or preview"
                    : "Filter inbox threads starting with the first page");
            rows.setContentDescription(history ? "Local conversation history"
                    : scoped ? "Conversation search results" : searching ? "Local message results"
                    : folder ? state.list.title : "Local inbox threads");
            more.setText(searching ? "More results" : "Load older");
        }
        if (routeChanged && pull != null) {
            pull.done();
            if (!onChatList()) searchInUse = false;
        }
        if (changed && !history && !search.getText().toString().equals(query(state))) {
            updatingSearch = true;
            try {
                search.setText(query(state));
                search.setSelection(query(state).length());
            } finally {
                updatingSearch = false;
            }
        }
        showRecents();
        showTabs();
        boolean offer = readOnly && state.screen == Screen.THREADS && state.list == ThreadList.CHATS
                && NativeInboxController.hasQueryText(state.query);
        showAction(searchMessages, offer);
        if (offer) searchMessages.setText("Search messages for \u201c" + state.query.trim() + "\u201d");
        // The signed-in lists and search have no standing line.
        baseBanner = readOnly ? (history ? readOnlyLabel : "")
                : "Offline · No Messenger connection";
        if (!readOnly && pane.newerCount > 0) {
            baseBanner = "Offline · " + pane.newerCount
                    + (pane.newerCount == 1 ? " newer message" : " newer messages")
                    + (state.viewingReply ? " loaded below the original" : " loaded below the match");
        }
        trackSendBar(state);
        wearBars();
        showBanner();
        boolean failed = pane.error != NativeInbox.Error.NONE;
        boolean invalid = (searching || readOnly && state.screen == Screen.THREADS)
                && pane.error == NativeInbox.Error.INVALID_REQUEST;
        boolean hasMore = pane.nextCursor != null;
        submit.setVisibility(searching ? View.VISIBLE : View.GONE);
        boolean enabled = searching && (readOnly || !state.loading) && NativeInboxController.hasQueryText(state.messageQuery);
        submit.setEnabled(enabled);
        submit.setTextColor(enabled ? palette.link : palette.muted);
        showAction(newer, !readOnly && state.selectedMessageId != null && pane.newerCursor != null
                && !state.loading && !failed);
        showAction(match, !readOnly && state.selectedMessageId != null && !pane.rows.isEmpty());
        // The signed-in inbox loads both ways on its own.
        showAction(more, !readOnly && hasMore && !state.loading && !failed);
        boolean firstPage = adapter.getCount() == 0;
        NativeInboxEditor selected = controller.editorFor(state);
        if (composer != null && composer.model != selected) detachComposer();
        boolean attach = selected != null && composer == null;
        if (attach) composer = new Composer(selected);
        List<Pending> pending = selected == null ? Collections.emptyList() : selected.pending();
        boolean end = history && rows.atEnd();
        if (features != null && history && pane.rows != heard) {
            heard = pane.rows;
            features.historyChanged();
            if (sendBar != null) sendBar.nameReply();
        }
        adapter.archivedList = state.screen == Screen.THREADS && state.list == ThreadList.ARCHIVED;
        adapter.firstUnread = history ? state.firstUnread : null;
        adapter.chatName = history ? heading.getText().toString() : null;
        showStart();
        if (state.screen == Screen.SEARCH) {
            adapter.searching(state.messageQuery);
            adapter.ownName = ownName;
            if (routeChanged && features != null && ownName.isEmpty()) readOwnName();
        }
        if (features != null && state.screen == Screen.THREADS && !changed && !firstPage && !routeChanged && !reset
                && rows.visiblePosition() == 0) reorder();
        boolean waited = adapter.submit(state.screen, pane.rows, state.selectedMessageId, pending, state.viewingReply,
                waiting(state));
        if (!history) showTypingRows();
        showPresence();
        boolean typed = showTypist();
        if (changed || firstPage || reset) {
            if (history && state.selectedMessageId == null) restoreHistory(controller.historyPosition(state));
            else rows.restorePosition(adapter.receivedPosition(pane.firstVisible), pane.topOffsetPx);
            if (controller.takeVisibleMatch(state)) rows.keepMatch(adapter.receivedPosition(pane.newerCount));
        } else if (follow && adapter.getCount() > 0) {
            int at = -1;
            // A row of several pictures is found again by any of them that is still there.
            for (String key : heldKeys) if (at < 0) at = adapter.find(key);
            int target = jumping == null ? -1 : adapter.find(jumping);
            if (target >= 0) rows.restorePosition(target, rows.getHeight() / 4);
            else if (newest && history) rows.followEnd();
            else rows.restorePosition(newest ? 0 : at >= 0 ? at : Math.min(heldPosition, adapter.getCount() - 1),
                    newest ? 0 : heldTop);
        } else if ((waited || typed) && end) rows.followEnd();
        showNotice();
        if (state.selectedMessageId == null) litWindow = null;
        else if (readOnly && history && pane.loaded && !state.selectedMessageId.equals(litWindow)
                && adapter.find(state.selectedMessageId) >= 0) {
            litWindow = state.selectedMessageId;
            if (!litWindow.equals(state.firstUnread)) highlight(litWindow);
            // Opened at the bottom edge for want of later rows. They move it up unless a finger comes first.
            if (pane.newerCount == 0 && pane.newerCursor != null) jumping = litWindow;
            focusMessage(litWindow);
        }
        rows.keepsEnd(history && state.selectedMessageId == null);
        rows.holds(history);
        placeButton();
        if (attach) composer.attach();
        if (kept != null && overlay != null && kept != choosing) {
            choosing = kept;
            fillOverlay();
        }
        if (entering != null && pane.loaded) enter();
        if (follow && newest && history && !pane.rows.isEmpty() && !pane.rows.get(0).id.equals(newestBefore)
                && !controller.fromOwner(pane.rows.get(0))) arrived(false);
        if (state != controller.state()) return;
        long ticket = state.server == null ? 0 : state.server.ticket;
        if (ticket != serverTicket) {
            if (serverTicket != 0 && features != null) features.endServerSearch(serverTicket);
            serverTicket = ticket;
        }
        if (state.server != null && state.server.status == ServerSearch.Status.PENDING) pollLater();
        else if (searching && state.updatesAvailable && state.server != null) rereadServer(state.server);
        rows.watchHead((!readOnly || features != null) && history && state.selectedMessageId == null && state.searchThreadId == null && (readOnly || !state.loading) && !state.savingActivity
                && !state.updatesAvailable && !failed && !pane.rows.isEmpty()
                && unmarkedHead(pane.rows) ? this::markVisibleHead : null);
        // Preserve a paged snapshot, a search (including its exact match), and any scroll
        // position. Refresh those only on explicit request, with fresh cursors in both directions.
        if (readOnly) catchUp();
        else if (state.updatesAvailable && !state.loading && !failed && !pane.paged && !searching
                && state.selectedMessageId == null && atNewest()) {
            controller.refreshUpdates(state, this::atNewest);
        }
        findWhenLoaded();
    }

    /** Between the list of chats and a chat, or a chat and a search, the page changes with a movement. */
    private void leave(State before, State after) {
        if (features == null || !readOnly || before == null || before.closed || entering != null) return;
        if (before.screen == after.screen && Objects.equals(before.selectedThreadId, after.selectedThreadId)) return;
        entering = features.leave(screen, depth(after) >= depth(before) ? 1 : -1);
        // A chat that takes longer to read is shown empty rather than late.
        if (entering != null) screen.postDelayed(enter, 150);
    }

    private static int depth(State state) {
        return state.screen == Screen.THREADS ? 0 : state.screen == Screen.SEARCH ? 1 : 2;
    }

    private void enter() {
        screen.removeCallbacks(enter);
        Runnable go = entering;
        entering = null;
        if (go != null) go.run();
    }

    /** The row at the foot of the chat is new: before it is first drawn, it starts to rise. */
    private void arrived(boolean own) {
        if (features == null) return;
        ViewTreeObserver tree = rows.getViewTreeObserver();
        tree.addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
            @Override public boolean onPreDraw() {
                rows.getViewTreeObserver().removeOnPreDrawListener(this);
                int last = rows.getChildCount() - 1;
                if (!disposed && last >= 0 && rows.atEnd()) features.arrive(rows, own);
                if (own && sendBar != null) sendBar.landed();
                return true;
            }
        });
    }

    /** The next frame shows what moved. Until then the rows still stand where the first change found them. */
    private boolean reordering;

    /** The rows of the chat list are about to change: those that move are seen to. */
    private void reorder() {
        if (reordering) return;
        Map<String, Integer> stood = new HashMap<>();
        int first = rows.getFirstVisiblePosition();
        for (int i = 0; i < rows.getChildCount(); i++) {
            String key = adapter.key(first + i);
            if (key != null) stood.put(key, rows.getChildAt(i).getTop());
        }
        if (stood.isEmpty()) return;
        reordering = true;
        ViewTreeObserver tree = rows.getViewTreeObserver();
        tree.addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
            @Override public boolean onPreDraw() {
                rows.getViewTreeObserver().removeOnPreDrawListener(this);
                reordering = false;
                if (disposed || displayed == null || displayed.screen != Screen.THREADS) return true;
                Map<View, Integer> moves = new HashMap<>();
                boolean moved = false;
                int top = rows.getFirstVisiblePosition();
                for (int i = 0; i < rows.getChildCount(); i++) {
                    String key = adapter.key(top + i);
                    if (key == null) continue;
                    View row = rows.getChildAt(i);
                    Integer from = stood.get(key);
                    if (from != null && from == row.getTop()) continue;
                    moves.put(row, from == null ? null : from - row.getTop());
                    moved |= from != null;
                }
                // A page of other chats altogether is not a chat that moved.
                if (moved) features.reorder(moves);
                return true;
            }
        });
    }

    /** Whether the list on show is at its newest end: not a search, nor a window around a message. */
    private boolean live() {
        return displayed.screen != Screen.SEARCH && displayed.selectedMessageId == null;
    }

    /**
     * Whether the list takes in changes by itself. A signed-in window or search does, so that what a press
     * on it checks is the row as it is; those of the local inbox hold still.
     */
    private boolean follows() {
        return readOnly || live();
    }

    /** A window that could not be read again shows rows that may be gone: nothing is done with them. */
    private boolean stale() {
        return displayed.selectedMessageId != null && displayed.history.error != NativeInbox.Error.NONE;
    }

    /** Read the signed-in list again after a change, without moving the reader. Returns whether a read is due. */
    private boolean catchUp() {
        // The local panel holds the list still. The overlay reads on, and closes when what it holds changes.
        if (!current() || !follows() || choosing != null && overlay == null || displayed.loading || !displayed.active().loaded
                || displayed.active().error != NativeInbox.Error.NONE
                || !growing && !displayed.updatesAvailable) return false;
        int depth = displayed.active().rows.size();
        if (growing) controller.refreshInPlace(displayed, depth + NativeInboxController.DEFAULT_PAGE_SIZE);
        else if (live() && atNewest()) controller.refreshUpdates(displayed, this::atNewest);
        else controller.refreshInPlace(displayed, depth);
        growing = false;
        return true;
    }

    /** Whether older rows of the list on show can be asked for. A search pages its own server matches. */
    private boolean serverHasOlder() {
        if (features == null || !live()) return false;
        // The unread chats are the saved ones: opening that list asks Messenger for nothing.
        if (displayed.screen == Screen.THREADS)
            return displayed.list != ThreadList.UNREAD && !NativeInboxController.hasQueryText(query(displayed));
        return true;
    }

    private boolean sealedOpen() {
        NativeInbox.Message thread = displayed.screen == Screen.HISTORY ? threadRow(displayed) : null;
        return thread != null && thread.encrypted;
    }

    private long askOlder(long shownMs) {
        return sealedOpen() ? features.askSealed(olderThread(), shownMs) : features.askOlder(olderThread(), shownMs);
    }

    private String olderThread() {
        return displayed.screen == Screen.HISTORY ? displayed.selectedThreadId : null;
    }

    private boolean oldestWithin(int ahead) {
        return displayed.screen == Screen.HISTORY ? rows.visiblePosition() <= ahead
                : rows.getLastVisiblePosition() >= adapter.getCount() - 1 - ahead;
    }

    /** How near the end the reader is before more is asked of the server. Saved rows page as ever. */
    private int serverReach() {
        return DataSaver.reach(features != null && features.sparingData(), AHEAD);
    }

    /** Whether the reader is close to where saved rows end or a hole can start. */
    private boolean nearGap() {
        int reach = serverReach();
        if (displayed.active().nextCursor == null && oldestWithin(reach)) return true;
        long floor = older >> 3;
        if (displayed.screen != Screen.HISTORY || floor <= 0) return false;
        long time = adapter.time(Math.max(0, rows.visiblePosition() - reach));
        return time > 0 && time <= floor;
    }

    /** After each layout or scroll of the signed-in inbox: load before the reader gets to the end. */
    private void loadAhead() {
        if (!current() || choosing != null) return;
        NativeInboxController.Pane pane = displayed.active();
        if (!pane.loaded || displayed.loading || pane.error != NativeInbox.Error.NONE || catchUp()) return;
        if (displayed.screen == Screen.SEARCH && oldestWithin(serverReach())) moreFromServer();
        if (pane.nextCursor != null && oldestWithin(AHEAD)) {
            controller.loadMore(displayed.screen);
            return;
        }
        if (displayed.selectedMessageId != null && pane.newerCursor != null && !controller.atLateEdge()
                && rows.getLastVisiblePosition() >= adapter.getCount() - 1 - AHEAD) {
            controller.loadNewerHistory();
            return;
        }
        if (aroundWindow()) {
            fillAround();
            return;
        }
        if (displayed.selectedMessageId != null && pane.newerCursor == null && rows.atEnd()) {
            controller.becomeLive(displayed);
            return;
        }
        if (!serverHasOlder()) return;
        int state = (int) (older & 7);
        boolean gap = nearGap();
        if (!olderAsked && (gap || displayed.screen == Screen.HISTORY)
                || gap && (state == NativeHistory.STORED || state == NativeHistory.LOADED)) {
            olderAsked = true;
            older = askOlder(gap ? 0 : Long.MAX_VALUE);
        } else if (!gap && state == NativeHistory.FAILED) {
            olderAsked = false; // Coming back asks again.
        }
        showNotice();
        showStart();
    }

    /** Whether the server can be asked for what is missing around the message a window was opened at. */
    private boolean aroundWindow() {
        return features != null && readOnly && displayed.screen == Screen.HISTORY && displayed.selectedMessageId != null
                && !sealedOpen() && !(displayed.history.newerCursor == null && rows.atEnd()
                        && (around == null || around[2] == 0) && !controller.endsEarly());
    }

    private int aroundState() { return around == null ? NativeHistory.UNAVAILABLE : (int) around[0]; }

    private void askAround(long top, long at, long bottom) {
        around = features.around(displayed.selectedThreadId, top, at, bottom);
        if (around == null || !controller.windowEdges(displayed, around[1], around[2])) return;
        growing = true;
        rows.checkAfterLayout();
    }

    /** Loads what is missing near the rows on screen, a page at a time, before the reader gets there. */
    private void fillAround() {
        int first = rows.visiblePosition() - serverReach(), last = rows.getLastVisiblePosition() + serverReach();
        int state = aroundState(), opened = adapter.find(displayed.selectedMessageId);
        long at = opened < 0 ? 0 : adapter.time(opened);
        // At either end of the rows, whatever is missing beyond is near.
        long top = first <= 0 ? 0 : adapter.time(first), bottom = adapter.time(last);
        if (bottom == 0) bottom = Long.MAX_VALUE;
        if (at <= 0 || state == NativeHistory.LOADING) return;
        boolean near = around == null || around[1] > 0 && top <= around[1] || around[2] > 0 && bottom >= around[2];
        if (near && state != NativeHistory.FAILED) askAround(top, at, bottom);
        else if (!near && state == NativeHistory.FAILED) around = null; // Coming back asks again.
        showNotice();
        showStart();
    }

    private ChatStart chatStart;

    /**
     * The head of a chat, once nothing older is saved or on the server. An encrypted chat of a phone that has
     * not joined the secure storage has nothing more to show, so its head is there at once.
     */
    private void showStart() {
        NativeInboxController.Pane pane = displayed.active();
        NativeInbox.Message row = readOnly && features != null && displayed.screen == Screen.HISTORY ? threadRow(displayed) : null;
        if (row == null || !pane.loaded || pane.nextCursor != null || pane.rows.isEmpty()
                || (state(row) & 7) != NativeHistory.COMPLETE
                        && !(row.encrypted && (older & 7) == NativeHistory.UNAVAILABLE)) {
            adapter.start(null);
            return;
        }
        if (chatStart == null || !chatStart.thread.equals(row.threadId)) {
            ChatStart made = new ChatStart(context, density, palette, row.threadId);
            made.note.setVisibility(row.encrypted ? View.VISIBLE : View.GONE);
            made.title(NativeWebInbox.title(row));
            features.avatar(made.picture, row.threadId);
            features.profile(row.threadId, made::person);
            made.ink(startInk(), palette);
            chatStart = made;
        }
        chatStart.offer(row.encrypted ? features.restoring() : null);
        adapter.start(chatStart);
    }

    /** The answer about older rows, of a window or of the chat at its newest end. */
    private long state(NativeInbox.Message row) {
        if (displayed.selectedMessageId == null || row.encrypted) return older;
        int state = aroundState();
        return (state == NativeHistory.STORED || state == NativeHistory.LOADED) && around[1] == 0
                ? NativeHistory.COMPLETE : NativeHistory.UNAVAILABLE;
    }

    /** A request for older rows ended. {@code again} forgets earlier answers: the session is a new one. */
    void refreshOlder(boolean again) {
        if (disposed || !readOnly || displayed == null) return;
        if (again) {
            olderAsked = false;
            around = null;
        } else if (around != null && aroundState() == NativeHistory.LOADING && displayed.selectedThreadId != null) {
            askAround(0, 0, 0);
            growing |= aroundState() == NativeHistory.LOADED;
        } else if (olderAsked && serverHasOlder()) {
            boolean waiting = (older & 7) == NativeHistory.LOADING;
            older = sealedOpen() ? features.sealedState(olderThread()) : features.olderState(olderThread());
            growing |= waiting && (older & 7) == NativeHistory.LOADED;
        }
        showNotice();
        showStart();
        rows.checkAfterLayout();
    }

    private void showNotice() {
        State state = displayed;
        NativeInboxController.Pane pane = state.active();
        boolean failed = pane.error != NativeInbox.Error.NONE;
        boolean invalid = pane.error == NativeInbox.Error.INVALID_REQUEST
                && (state.screen == Screen.SEARCH || readOnly && state.screen == Screen.THREADS);
        String notice = notice(state, pane, invalid);
        if (!failed && !state.loading && !lastActionNotice.isEmpty()) notice = lastActionNotice;
        boolean server = readOnly && !failed && pane.loaded && olderAsked && serverHasOlder();
        if (server && (older & 7) == NativeHistory.LOADING && pane.nextCursor == null && oldestWithin(0)) {
            notice = state.screen == Screen.HISTORY ? "Loading older messages…" : "Loading older chats…";
        }
        boolean window = readOnly && !failed && pane.loaded && state.selectedMessageId != null;
        if (window && aroundState() == NativeHistory.LOADING && pane.nextCursor == null && oldestWithin(0)) {
            notice = "Loading older messages…";
        }
        if (!notice.contentEquals(status.getText())) status.setText(notice);
        status.setVisibility(notice.isEmpty() ? View.GONE : View.VISIBLE);
        boolean unfilled = window && aroundState() == NativeHistory.FAILED;
        boolean refused = server && olderRefused() || unfilled;
        boolean unanswered = !failed && state.screen == Screen.SEARCH && state.server != null
                && state.server.status == ServerSearch.Status.FAILED;
        String action = failed || unanswered ? "Retry" : !refused ? "Inbox updated · Refresh"
                : unfilled ? "Couldn’t load more messages · Retry"
                : state.screen == Screen.HISTORY ? "Couldn’t load older messages · Retry" : "Couldn’t load older chats · Retry";
        if (!action.contentEquals(retry.getText())) retry.setText(action);
        showAction(retry, !state.loading && !invalid
                && (failed || refused || unanswered || state.updatesAvailable && !(readOnly && follows())));
    }

    private void addListGestures(FrameLayout area) {
        pull = new PullRefresh(context, density, palette, this::pullable, this::pulled);
        FrameLayout.LayoutParams top = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        top.topMargin = dp(4);
        area.addView(pull, top);
        stage.overRows(pull);
        rows.pull = pull;
        recents = new RecentPanel(context, density, palette, new RecentPanel.Host() {
            @Override public void open(String thread) { openRecent(thread); }
            @Override public void remove(String thread) { forget(thread); }
            @Override public void clear() { forget(null); }
            @Override public void describe(String thread, TextView picture,
                    java.util.function.Consumer<String> name) {
                features.avatar(picture, thread);
                for (NativeInbox.Message row : controller.state().threads.rows) {
                    if (row.threadId.equals(thread)) {
                        name.accept(NativeWebInbox.title(row));
                        return;
                    }
                }
                features.chatHeading(thread, name);
            }
        });
        recents.setBackgroundColor(palette.background);
        area.addView(recents, new FrameLayout.LayoutParams(-1, -1));
        search.setOnFocusChangeListener((view, focused) -> {
            if (!focused) searchInUse = false;
            showRecents();
        });
        // The box can be given the focus without being asked for, so focus alone does not count.
        search.setOnTouchListener((view, event) -> {
            if (event.getActionMasked() == MotionEvent.ACTION_UP) useSearch();
            return false;
        });
        search.setOnClickListener(view -> useSearch());
    }

    private void useSearch() {
        searchInUse = true;
        showRecents();
    }

    /** The bar, the Menu page and the numbers, as the screen on show has them. */
    private void showTabs() {
        // What is over the chats goes up with them, but not while something is looked for.
        stage.floats(readOnly && !disposed && displayed != null && displayed.screen == Screen.THREADS
                && (displayed.list == ThreadList.CHATS || displayed.list == ThreadList.UNREAD)
                && !searchInUse && !NativeInboxController.hasQueryText(query(displayed)));
        if (tabs == null || disposed || displayed == null) return;
        boolean list = onChatList();
        boolean searching = searchInUse || NativeInboxController.hasQueryText(query(displayed));
        TabRules.Tab chosen = controller.menuTab() ? TabRules.Tab.MENU : TabRules.Tab.CHATS;
        boolean menu = TabRules.menu(chosen, list);
        if (menu && menuPage == null) buildMenu();
        if (menuPage != null) menuPage.setVisibility(menu ? View.VISIBLE : View.GONE);
        chatsPage.setVisibility(menu ? View.GONE : View.VISIBLE);
        tabs.view.setVisibility(TabRules.bar(list, searching) ? View.VISIBLE : View.GONE);
        tabs.choose(chosen);
        NativeInboxController.Pane pane = displayed.threads;
        if (!list || searching || !pane.loaded || pane.rows == countedRows) return;
        countedRows = pane.rows;
        int unread = 0;
        // As the rows' own dots have it, over the chats loaded so far.
        for (NativeInbox.Message row : pane.rows) if (row.unread > 0 || row.marked) unread++;
        tabs.count(TabRules.Tab.CHATS, unread);
        // After this frame: the first one must not wait for a second list.
        tabs.view.post(() -> {
            if (!disposed) features.requestsWaiting(waiting -> {
                if (!disposed) tabs.count(TabRules.Tab.MENU, waiting);
            });
        });
    }

    private void pressTab(TabRules.Tab tab) {
        if (!sameRoute(controller.state()) || !onChatList()) return;
        hideKeyboard();
        boolean menu = tab == TabRules.Tab.MENU;
        if (menu == controller.menuTab()) {
            if (!menu && adapter.getCount() > 0) rows.restorePosition(0, 0);
            return;
        }
        if (menu) saveViewport();
        Runnable go = features.leave(screen, 0);
        controller.menuTab(menu);
        showTabs();
        if (go != null) go.run();
        // The open account is in the middle again, and one that was added is there.
        if (menu && menuList != null) { menuList.reset(); fillMenu(); }
        if (menu) readOwnName();
    }

    /** A chat asked for from outside, or a tap on the chats' own notification, is under Chats. */
    void showChats() {
        if (disposed) return;
        controller.menuTab(false);
        showTabs();
    }

    private void buildMenu() {
        menuPage = new LinearLayout(context);
        menuPage.setOrientation(LinearLayout.VERTICAL);
        TextView title = label(TabRules.Tab.MENU.title, 22, palette.ink, true);
        title.setMinHeight(dp(64));
        title.setGravity(Gravity.CENTER_VERTICAL);
        title.setPadding(dp(16), 0, dp(16), 0);
        ScreenParts.heading(title);
        menuPage.addView(title, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout content = new LinearLayout(context);
        content.setOrientation(LinearLayout.VERTICAL);
        ScrollView scroll = new ScrollView(context);
        scroll.addView(content, new ScrollView.LayoutParams(-1, -2));
        menuPage.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        menuList = new SettingsList(content, palette, new SettingsList.Host() {
            @Override public android.graphics.drawable.Drawable icon(SettingsRows.Row row) {
                return features.menuIcon(row);
            }
            @Override public void avatar(TextView picture) { features.ownAvatar(picture); }
            @Override public View head(String account, String name) {
                AccountCarousel.Host accounts = features.accounts();
                return accounts == null || account == null ? null : new AccountCarousel(context, palette, accounts, account, name);
            }
            @Override public void press(SettingsRows.Id id) { pressMenu(id); }
            @Override public void set(SettingsRows.Id id, boolean on) {}
        });
        screen.addView(menuPage, 1, new LinearLayout.LayoutParams(-1, 0, 1));
        fillMenu();
        readOwnName();
    }

    private void fillMenu() { menuList.show(features.ownAccount(), ownName, SettingsRows.menu()); }

    private void readOwnName() {
        features.ownName(name -> {
            if (disposed || name.equals(ownName)) return;
            ownName = name;
            if (menuList != null) fillMenu();
            if (displayed.screen != Screen.SEARCH || adapter.ownName.equals(name)) return;
            adapter.ownName = name;
            adapter.notifyDataSetChanged();
        });
    }

    private void pressMenu(SettingsRows.Id id) {
        if (!sameRoute(controller.state()) || !onChatList() || !controller.menuTab()) return;
        switch (id) {
            case REQUESTS: showList(ThreadList.REQUESTS); break;
            case ARCHIVED: showList(ThreadList.ARCHIVED); break;
            case SPAM: showList(ThreadList.SPAM); break;
            case SETTINGS: features.openSettings(); break;
            default: break;
        }
    }

    boolean onChatList() {
        return displayed != null && displayed.screen == Screen.THREADS && displayed.list == ThreadList.CHATS;
    }

    /** The recent searches stand where the list is, while the search box is in use and empty. */
    private void showRecents() {
        if (recents == null || disposed) return;
        List<String> threads = new java.util.ArrayList<>();
        if (searchInUse && onChatList() && search.getText().toString().isEmpty()) {
            for (String thread : features.recentSearches()) if (!features.removed(thread)) threads.add(thread);
        }
        if (threads.isEmpty()) recents.hide();
        else recents.show(threads);
        // The list keeps its place underneath, unseen and unread by TalkBack.
        rows.setVisibility(threads.isEmpty() ? View.VISIBLE : View.INVISIBLE);
        showTabs();
    }

    /** A chat opened from a filtered list or from the search of all chats. */
    private void rememberIfSearched(String thread) {
        if (features == null || !readOnly) return;
        boolean searched = displayed.screen == Screen.SEARCH ? displayed.searchThreadId == null
                : onChatList() && NativeInboxController.hasQueryText(query(displayed));
        if (searched) features.rememberSearch(thread);
    }

    private void openRecent(String thread) {
        if (!current() || !onChatList()) return;
        features.rememberSearch(thread);
        searchInUse = false;
        hideKeyboard();
        showRecents();
        saveViewport();
        controller.openThread(thread);
    }

    private void forget(String thread) {
        features.forgetSearch(thread);
        showRecents();
    }

    private boolean pullable() {
        return current() && onChatList() && !NativeInboxController.hasQueryText(query(displayed)) && atNewest();
    }

    /**
     * Reads the saved list again. The connection pushes what is new, so there is nothing to ask it for; a
     * lost one is tried again now instead of after its wait.
     */
    private void pulled() {
        if (!current() || !onChatList()) return;
        if (!features.connected()) {
            pull.say(features.reconnect() ? PullRefresh.CONNECTING : PullRefresh.OFFLINE);
            return;
        }
        pull.say(PullRefresh.WAITING);
        controller.refreshInPlace(displayed,
                Math.max(displayed.active().rows.size(), NativeInboxController.DEFAULT_PAGE_SIZE));
    }

    /** A second tap on a message's text: the heart, or back again. The checks are those of the reactions bar. */
    private void heart(NativeInbox.Message shown) {
        if (!current()) return;
        String heart = MessageActions.QUICK.get(0);
        for (NativeInbox.Message now : displayed.history.rows) {
            if (!now.id.equals(shown.id)) continue;
            if (reactionGeneration(now) < 0) return;
            sendBar.react(now.threadId, now.id, MessageActions.sameReaction(now.myReaction, heart) ? "" : heart);
            return;
        }
    }

    private boolean olderRefused() {
        return readOnly && olderAsked && (older & 7) == NativeHistory.FAILED && serverHasOlder() && nearGap();
    }

    // The name comes from the thread row already loaded for the list, if any.
    /** A search hit or notification can open a chat beyond the list page.
     * A newer lookup, navigation or sign-out retires the old callback. */
    void refreshHeading() {
        if (disposed || features == null || displayed == null) return;
        String thread = titledThread(displayed);
        if (thread == null) return;
        long generation = ++headingGeneration;
        if (displayed.screen == Screen.HISTORY && threadRow(displayed) == null) features.chatHome(thread, home -> {
            if (!disposed && displayed.screen == Screen.HISTORY && thread.equals(displayed.selectedThreadId)) controller.openThread(home);
        });
        features.chatHeading(thread, title -> {
            if (!disposed && generation == headingGeneration && thread.equals(titledThread(displayed)) && title != null && !title.trim().isEmpty()
                    && !title.contentEquals(heading.getText())) {
                heading.setText(title);
                if (displayed.screen == Screen.HISTORY && !title.equals(adapter.chatName)) {
                    adapter.chatName = title;
                    adapter.notifyDataSetChanged();
                }
                showHeaderPicture(displayed.screen == Screen.HISTORY ? thread : null);
            }
        });
    }

    /** The chat whose name is the heading: the open one, or the one being searched. */
    private static String titledThread(State state) {
        return state.screen == Screen.HISTORY ? state.selectedThreadId
                : state.screen == Screen.SEARCH ? state.searchThreadId : null;
    }

    private static NativeInbox.Message threadRow(State state) {
        for (NativeInbox.Message row : state.threads.rows) {
            if (row.threadId.equals(titledThread(state))) return row;
        }
        return null;
    }

    private void restoreHistory(HistoryPosition position) {
        int index = adapter.locate(position);
        if (index < 0 || index >= adapter.getCount()) rows.followEnd();
        else rows.restorePosition(index, position.top);
    }

    private boolean unmarkedHead(List<NativeInbox.Message> rows) {
        int at = NativeInboxRows.head(rows);
        return at >= 0 && (readOnly || rows.get(at).activity.read != NativeInbox.Activity.READ)
                && !headMark(rows, at).equals(attemptedHead);
    }

    /** What seeing the newest message marks as read. A new reaction or event line is one more thing to be seen. */
    private static String headMark(List<NativeInbox.Message> rows, int head) {
        int news = 0;
        for (int i = 0; i < Math.min(rows.size(), head + NEWS_ROWS); i++) {
            NativeInbox.Message row = rows.get(i);
            news = 31 * news + (row.event() ? row.id.hashCode() : row.reactions == null ? 0 : row.reactions.hashCode());
        }
        return head < 0 ? "" : rows.get(head).id + " " + news;
    }

    private void markVisibleHead() {
        if (!current() || choosing != null || displayed.screen != Screen.HISTORY
                || displayed.selectedMessageId != null || displayed.history.rows.isEmpty()
                || displayed.loading && !readOnly || displayed.savingActivity || displayed.updatesAvailable) return;
        int headIndex = NativeInboxRows.head(displayed.history.rows);
        if (headIndex < 0) return;
        NativeInbox.Message head = displayed.history.rows.get(headIndex);
        String mark = headMark(displayed.history.rows, headIndex);
        if (mark.equals(attemptedHead) || !readOnly && head.activity.read == NativeInbox.Activity.READ) return;
        // The newest received row can be offscreen behind a long pending queue.
        int position = adapter.receivedPosition(headIndex);
        if (!rows.visibleEndOf(position)) return;
        attemptedHead = mark;
        rows.watchHead(null);
        if (readOnly) {
            if (features != null && head.threadId.equals(displayed.selectedThreadId)) features.viewed(head.threadId, head.id);
            if (expiry != null && head.threadId.equals(displayed.selectedThreadId)) expiry.seen(head.threadId, head.id);
        } else controller.changeActivity(displayed, head, NativeInboxActivity.MARK_READ);
    }

    /** From the pinned or shared media of a chat. */
    private void showInChat(NativeInbox.Message row) {
        if (!current() || jumpTo(row.threadId, row.id)) return;
        hideKeyboard();
        if (composer != null && composer.current()) composer.flush();
        saveViewport();
        controller.showMessage(row.threadId, row.id);
    }

    private void openReply(Reply target) {
        if (readOnly) {
            if (!current() || choosing != null || jumpTo(displayed.selectedThreadId, target.id)
                    || displayed.loading) return;
            hideKeyboard();
            saveViewport();
            controller.openReply(displayed, target);
            return;
        }
        if (!current() || composer == null || !composer.current() || composer.removing != null
                || choosing != null || !composer.model.ownsReply(target)) return;
        hideKeyboard();
        composer.flush();
        saveViewport();
        controller.openReply(displayed, target);
    }

    /**
     * Scrolls the chat on screen to one of its loaded messages and lights it. Nothing else changes:
     * no read, and the composer and keyboard stay as they are.
     */
    private boolean jumpTo(String thread, String id) {
        if (!readOnly || displayed.screen != Screen.HISTORY || !thread.equals(displayed.selectedThreadId)) {
            return false;
        }
        int at = adapter.find(id);
        if (at < 0) return false;
        boolean move = !rows.shows(at);
        boolean animate = ValueAnimator.areAnimatorsEnabled();
        highlight(id);
        if (move) {
            jumping = id;
            if (animate) rows.glide(at, rows.getHeight() / 4);
            else rows.restorePosition(at, rows.getHeight() / 4);
        }
        // A screen reader is put on the message once it has come to rest.
        if (move && animate) composition.postDelayed(() -> focusMessage(id), FADE_MS);
        else focusMessage(id);
        return true;
    }

    private void highlight(String id) {
        unlight();
        lit = true;
        adapter.highlight(id);
        // With animations removed the light goes out at once, without a fade.
        if (ValueAnimator.areAnimatorsEnabled()) {
            fade = ValueAnimator.ofFloat(1f, 0f);
            fade.setStartDelay(LIT_MS - FADE_MS);
            fade.setDuration(FADE_MS);
            fade.addUpdateListener(animation -> {
                adapter.glow((Float) animation.getAnimatedValue());
                for (int i = 0; i < rows.getChildCount(); i++) adapter.paint(rows.getChildAt(i));
            });
            fade.start();
        }
        rows.postDelayed(unlit, LIT_MS);
    }

    private void unlight() {
        jumping = null;
        rows.removeCallbacks(unlit);
        if (fade != null) fade.cancel();
        fade = null;
        if (!lit) return;
        lit = false;
        adapter.highlight(null);
    }

    private void toLatest() {
        if (current() && displayed.screen == Screen.HISTORY) toNewest(true);
    }

    /** The newest message, from wherever in its chat the reader is: after a send, or on request. */
    private void toNewest() { toNewest(false); }

    private void toNewest(boolean falling) {
        if (!readOnly || disposed) return;
        State state = controller.state();
        if (state.screen != Screen.HISTORY) return;
        // In a window, or before a new state is drawn, rendering the chat puts the list at its end.
        boolean here = state.selectedMessageId == null && current();
        jumping = null;
        controller.showNewest();
        rows.stopFling();
        if (here && falling) rows.fallToEnd();
        else if (here) rows.followEnd();
        placeButton();
    }

    /** A notification ends at the newest message of its chat, also when the reader was elsewhere in it. */
    void openAtNewest(String thread) {
        controller.menuTab(false);
        if (disposed) return;
        controller.openThread(thread);
        toNewest();
    }

    /** Shows the arrow while the newest message is out of view, and counts what arrived meanwhile. */
    private void placeButton() {
        if (down == null || disposed || displayed == null) return;
        List<NativeInbox.Message> list = displayed.history.rows;
        boolean chat = displayed.screen == Screen.HISTORY && adapter.getCount() > 0 && !list.isEmpty();
        boolean window = displayed.selectedMessageId != null;
        boolean away = chat && (window && displayed.history.newerCursor != null
                || !rows.nearEnd(dp(LatestButton.SIZE_DP)));
        if (chat && !window && (!away || seenNewest == null)) seenNewest = list.get(0).id;
        down.count(away && !window ? arrivedSince(list) : 0);
        boolean shown = away && choosing == null;
        if (shown && down.getVisibility() != View.VISIBLE && features != null) features.pop(down);
        showAction(down, shown);
    }

    /** Messages of others above the one that was newest at the bottom, or 0 when that one is not loaded. */
    private int arrivedSince(List<NativeInbox.Message> list) {
        int count = 0;
        for (NativeInbox.Message row : list) {
            if (row.id.equals(seenNewest)) return count;
            if (!row.event() && !controller.fromOwner(row)) count++;
        }
        return 0;
    }

    /** Only saved, active messages in a sendable conversation offer network actions. */
    private boolean canReactTo(NativeInbox.Message message) {
        return sendBar != null && sendBar.visible() && !message.unsent && !message.event() && displayed != null
                && displayed.screen == Screen.HISTORY && !stale() && sendBar.canReact(message.threadId);
    }

    private long reactionGeneration(NativeInbox.Message message) {
        if (!current() || choosing != null || displayed.loading || !canReactTo(message)
                || !displayed.history.rows.contains(message)) return -1;
        return sendBar.generation();
    }

    /**
     * Removing a reaction from the list of them: the same checks and the same path as from the held message,
     * made again at the press on the message as it is then.
     */
    private java.util.function.BooleanSupplier takeBack(NativeInbox.Message shown) {
        long opened = reactionGeneration(shown);
        if (shown.myReaction == null || opened < 0) return null;
        return () -> {
            if (!current()) return false;
            for (NativeInbox.Message now : displayed.history.rows) {
                if (!now.id.equals(shown.id)) continue;
                if (!shown.myReaction.equals(now.myReaction) || reactionGeneration(now) != opened) return false;
                sendBar.react(now.threadId, now.id, "");
                return true;
            }
            return false;
        };
    }

    /**
     * Reply and React for the media viewer, or null where the chat would not take them. The message need not be
     * on a loaded page, as the viewer also pages through older ones; a loaded copy of it is preferred.
     */
    private ViewerAnswer viewerAnswer(NativeInbox.Message shown) {
        NativeInbox.Message first = loadedCopy(shown);
        long opened = answerGeneration(first);
        if (opened < 0) return null;
        String mine = first.myReaction;
        return new ViewerAnswer() {
            @Override public boolean replies() { return !sendBar.editing(); }

            @Override public boolean reply() {
                NativeInbox.Message now = loadedCopy(shown);
                if (answerGeneration(now) != opened || sendBar.editing()) return false;
                sendBar.startReply(now);
                return true;
            }

            @Override public String mine() { return mine; }

            @Override public boolean react(String emoji) {
                NativeInbox.Message now = loadedCopy(shown);
                if (emoji == null || answerGeneration(now) != opened || !Objects.equals(mine, now.myReaction))
                    return false;
                return sendBar.react(now.threadId, now.id, MessageActions.sameReaction(emoji, mine) ? "" : emoji);
            }

            @Override public void another(java.util.function.Consumer<String> chosen) {
                if (features != null) features.pickEmoji(emoji -> {
                    if (emoji != null && EmojiText.count(emoji) == 1) chosen.accept(emoji);
                });
            }
        };
    }

    private NativeInbox.Message loadedCopy(NativeInbox.Message shown) {
        if (current() && displayed.screen == Screen.HISTORY)
            for (NativeInbox.Message row : displayed.history.rows)
                if (row.id.equals(shown.id) && row.threadId.equals(shown.threadId)) return row;
        return shown;
    }

    private long answerGeneration(NativeInbox.Message message) {
        return current() && choosing == null && !displayed.loading && canReactTo(message) ? sendBar.generation() : -1;
    }

    private long replyGeneration(NativeInbox.Message message) {
        return sendBar != null && !sendBar.editing() ? reactionGeneration(message) : -1;
    }

    /** Enough to fill the card of a tall screen and scroll back a little. */
    private static final int PREVIEW_ROWS = 30;
    /** The preview of a held chat, its rows and the chat, while it is open. */
    private ChatPreview preview;
    private NativeInboxAdapter previewRows;
    private InboxList previewList;
    private String previewThread;
    private ViewTreeObserver.OnPreDrawListener previewFollow;
    /** Moves with every held chat, so that a slower answer for another one opens nothing. */
    private long previewAsked;

    /**
     * Shows a held chat's newest messages over the list, with its menu. The rows are read from what is saved and
     * the chat is not opened, so it stays unread here and nobody is told it was seen.
     */
    private void preview(NativeInbox.Message chat, ChatPreview.Menu menu, List<NativeInbox.Message> found) {
        if (!(screen.getParent() instanceof ViewGroup)) return;
        closePreview(false);
        ViewGroup window = (ViewGroup) screen.getParent();
        String thread = chat.threadId;
        boolean any = found != null && !found.isEmpty();
        if (any) {
            InboxList list = new InboxList(context);
            list.setDivider(null);
            list.setVerticalScrollBarEnabled(false);
            list.setPadding(0, dp(8), 0, dp(8));
            list.setClipToPadding(false);
            list.setStackFromBottom(true);
            list.keepsEnd(true);
            NativeInboxAdapter shown = new NativeInboxAdapter(context, density, row -> {}, row -> {}, row -> {}, row -> {});
            shown.showWebThreads(controller::fromOwner, controller::isOwner);
            shown.features = features;
            shown.palette = palette;
            shown.accent = features.accent(thread);
            ThemeLook look = features.look(thread);
            shown.look(look);
            Drawable behind = features.backdrop(thread);
            shown.backdrop = behind != null;
            shown.chatName = menu.name;
            list.setBackground(behind);
            list.setAdapter(shown);
            shown.submit(Screen.HISTORY, found, null, Collections.emptyList());
            list.followEnd();
            previewRows = shown;
            previewList = list;
        }
        previewThread = thread;
        long asked = previewAsked;
        preview = new ChatPreview(context, palette, density, screen, previewList, menu, new ChatPreview.Listener() {
            @Override public void close() { if (asked == previewAsked) closePreview(true); }
            @Override public void open() {
                if (asked != previewAsked || preview == null) return;
                boolean may = current() && displayed.screen == Screen.THREADS;
                closePreview(false);
                if (!may) return;
                saveViewport();
                rememberIfSearched(thread);
                controller.openChat(chat);
            }
            @Override public void choose(ChatDetails.Item item) {
                if (asked != previewAsked || preview == null) return;
                closePreview(true);
                menu.choose.accept(item);
            }
        });
        window.addView(preview, new ViewGroup.LayoutParams(-1, -1));
        if (previewRows != null) {
            NativeInboxAdapter shown = previewRows;
            InboxList list = previewList;
            previewFollow = () -> {
                shown.follow(list);
                return true;
            };
            list.getViewTreeObserver().addOnPreDrawListener(previewFollow);
        }
        // A screen reader sees the preview alone until it closes.
        screenAccessibility = screen.getImportantForAccessibility();
        screen.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        features.dim(true);
        preview.come(features);
        preview.requestFocus();
    }

    /** The chat list was read again: the card shows what came in or was taken back meanwhile. */
    private void refreshPreview() {
        if (previewRows == null) return;
        long asked = previewAsked;
        controller.look(previewThread, PREVIEW_ROWS, found -> {
            if (disposed || asked != previewAsked || previewRows == null || found == null) return;
            boolean end = previewList.atEnd();
            previewRows.submit(Screen.HISTORY, found, null, Collections.emptyList());
            if (end) previewList.followEnd();
        });
    }

    /** @param done the chat is not being opened, so nothing it needs is kept */
    private boolean closePreview(boolean done) {
        if (preview == null) return false;
        ChatPreview open = preview;
        if (previewFollow != null) previewList.getViewTreeObserver().removeOnPreDrawListener(previewFollow);
        preview = null;
        previewRows = null;
        previewList = null;
        previewThread = null;
        previewFollow = null;
        previewAsked++;
        features.fadeOut((ViewGroup) open.getParent(), open);
        screen.setImportantForAccessibility(screenAccessibility);
        features.dim(false);
        if (done) features.previewed();
        return true;
    }

    private void showOptions(NativeInbox.Message message) {
        // An event line has nothing to reply to, forward, copy or remove.
        if (message.event()) return;
        if (readOnly && features != null && displayed != null && displayed.screen == Screen.THREADS) {
            if (!current()) return;
            hideKeyboard();
            String thread = message.threadId;
            boolean unread = message.unread > 0 || message.marked;
            long asked = ++previewAsked;
            features.heldMenu(thread, unread, chatRefresh(thread), () -> searchIn(thread), menu -> {
                if (disposed || asked != previewAsked || displayed.screen != Screen.THREADS) return;
                if (menu == null) features.listMenu(thread, unread, chatRefresh(thread), () -> searchIn(thread));
                else controller.look(thread, PREVIEW_ROWS, found -> {
                    if (!disposed && asked == previewAsked && displayed.screen == Screen.THREADS)
                        preview(message, menu, found);
                });
            });
            return;
        }
        if (readOnly) {
            if (!message.unsent && displayed != null && displayed.screen == Screen.HISTORY) hold(message);
            return;
        }
        if (!current() || displayed.loading || displayed.savingActivity || displayed.screen == Screen.SEARCH
                || !displayed.active().rows.contains(message)) return;
        dismissOptions();
        hideKeyboard();
        if (composer != null) composer.cancelRemoval();
        choosing = message;
        optionRoute = sendBar == null ? -1 : sendBar.generation();
        optionSend = canReactTo(message);
        long generation = ++optionGeneration;
        boolean history = displayed.screen == Screen.HISTORY;
        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(16), 0, 0, 0);
        TextView target = label(history ? message.display() : message.threadId, 14, palette.ink, true);
        target.setMaxLines(1);
        target.setEllipsize(TextUtils.TruncateAt.END);
        target.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        top.addView(target, new LinearLayout.LayoutParams(0, -2, 1));
        Runnable fromSearch = history && displayed.selectedMessageId != null
                ? controller.replyFromSearch(displayed, message) : null;
        if (fromSearch != null || history && composer != null && composer.current() && composer.model.canReply()) {
            top.addView(action("Reply", () -> {
                if (generation != optionGeneration || choosing != message || !current()) return;
                if (fromSearch != null) {
                    dismissOptions();
                    fromSearch.run();
                    return;
                }
                if (composer == null || !composer.current() || !composer.model.canReply()) return;
                dismissOptions();
                composer.startReply(Reply.from(message));
            }));
        }
        top.addView(action("Cancel", () -> {
            if (generation == optionGeneration && current()) dismissOptions();
        }));
        options.addView(top);
        if (history) {
            LinearLayout choices = new LinearLayout(context);
            for (int i = 1; i <= 6; i++) {
                boolean remove = message.activity.reaction == i;
                int choice = remove ? 0 : i;
                TextView button = action(NativeInboxActivity.symbol(i), () -> choose(generation, choice));
                button.setContentDescription((remove ? "Remove " : "React with ") + NativeInboxActivity.label(i));
                button.setTextSize(24);
                button.setPadding(0, dp(8), 0, dp(12));
                if (remove) {
                    GradientDrawable background = new GradientDrawable();
                    background.setColor(palette.chip);
                    background.setCornerRadius(dp(24));
                    button.setBackground(background);
                }
                choices.addView(button, new LinearLayout.LayoutParams(0, -2, 1));
            }
            options.addView(choices);
        } else {
            boolean unread = message.activity.read == NativeInbox.Activity.UNREAD;
            options.addView(action(unread ? "Mark as read" : "Mark as unread", () -> choose(generation,
                    unread ? NativeInboxActivity.MARK_READ : NativeInboxActivity.MARK_UNREAD)));
        }
        composition.setVisibility(View.GONE);
        if (sendBar != null) sendBar.choosing(true);
        options.setVisibility(View.VISIBLE);
    }

    /**
     * A long press in a signed-in chat: the message stays bright over the dimmed chat, with reactions beside
     * it and what can be done with it at the bottom edge. Every press is checked again against the overlay
     * it came from and the rows on screen, and names the message by ID. The session re-checks that a target
     * of Edit or Unsend is really the person's own message before anything goes out.
     */
    private void hold(NativeInbox.Message message) {
        if (!current() || displayed.loading || displayed.savingActivity || !displayed.active().rows.contains(message)
                || !(screen.getParent() instanceof ViewGroup)) return;
        ViewGroup window = (ViewGroup) screen.getParent();
        boolean removable = features != null && features.supportsRemoval() && follows() && !stale();
        MessageActions.Facts facts = facts(message, MessageActions.NO_REMOVAL);
        if (!removable && !MessageActions.reactions(facts) && MessageActions.available(facts).isEmpty()) return;
        dismissOptions();
        hideKeyboard();
        choosing = message;
        optionRoute = sendBar == null ? -1 : sendBar.generation();
        optionSend = canReactTo(message);
        heldNewest = displayed.active().rows.get(0).id;
        heldRemoval = MessageActions.NO_REMOVAL;
        removalPending = removable;
        heldSealedPin = false;
        long generation = ++optionGeneration;
        overlay = new MessageOverlay(context, palette, density, screen, () -> heldRow(generation),
                new MessageOverlay.Listener() {
                    @Override public void close() {
                        if (generation == optionGeneration) dismissOptions();
                    }
                    @Override public void action(MessageActions.Action chosen) { act(generation, chosen); }
                    @Override public void react(String emoji) { sendReaction(generation, emoji); }
                    @Override public void anotherReaction() { pickReaction(generation); }
                    @Override public void unsendConfirmed() { unsendHeld(generation); }
                });
        composerCovered = sendBar != null && sendBar.visible();
        if (composerCovered) {
            sendBar.choosing(true);
            keepComposerPlace();
        }
        fillOverlay();
        window.addView(overlay, new ViewGroup.LayoutParams(-1, -1));
        placeButton();
        // A screen reader sees the overlay alone until it closes.
        screenAccessibility = screen.getImportantForAccessibility();
        screen.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        if (features != null) features.dim(true);
        if (features != null) overlay.rise(features);
        overlay.requestFocus();
        overlay.focusMessage();
        if (removable) features.removalKind(message.threadId, scope -> removalAnswered(generation, scope));
        if (removable) features.sealedPin(message, may -> sealedPinAnswered(generation, may));
    }

    private MessageActions.Facts facts(NativeInbox.Message message, int removal) {
        MessageActions.Facts facts = new MessageActions.Facts();
        facts.kind = message.kind;
        facts.own = controller.fromOwner(message);
        facts.body = message.body;
        facts.card = message.card;
        facts.unsent = message.unsent;
        facts.pinned = message.pinned;
        // A message whose timer ran out is no longer among the chat's rows.
        facts.saved = displayed.active().rows.contains(message);
        facts.sendable = canReactTo(message);
        facts.modifiable = sendBar != null && sendBar.visible() && !stale() && sendBar.canModify(message.threadId);
        facts.forwardable = features != null && features.canForward(message);
        facts.copyable = features != null && features.canCopyFile(message);
        facts.tools = features != null;
        facts.reminders = features != null && features.reminders() && !message.unsaved && !stale();
        facts.removal = removal;
        facts.bumpable = !message.unsaved && facts.sendable && sendBar.canBump(message.threadId);
        // Of the held message only: nothing else asks.
        facts.sealedPin = message == choosing && heldSealedPin;
        return facts;
    }

    /** Hands the overlay what the held message offers now, and closes it when that is nothing. */
    private void fillOverlay() {
        MessageActions.Facts facts = facts(choosing, heldRemoval);
        List<MessageActions.Action> actions = MessageActions.available(facts);
        MessageOverlay.Model model = new MessageOverlay.Model();
        model.reactions = MessageActions.reactions(facts);
        if (actions.isEmpty() && !model.reactions && !removalPending) {
            dismissOptions();
            return;
        }
        Configuration window = context.getResources().getConfiguration();
        int width = window.screenWidthDp - Math.round((screen.getPaddingLeft() + screen.getPaddingRight()) / density);
        model.mine = choosing.myReaction;
        model.layout = MessageActions.arrange(actions,
                MessageActions.capacity(width, window.fontScale), removalPending);
        String said = choosing.card != null && choosing.body.isEmpty() && choosing.kind == NativeInbox.KIND_TEXT
                ? choosing.card.describe() : choosing.display();
        model.description = (facts.own ? "You" : choosing.sender()) + ". " + said;
        overlay.show(model);
    }

    private void removalAnswered(long generation, int scope) {
        if (generation != optionGeneration || overlay == null || !current() || confirmingUnsend) return;
        removalPending = false;
        heldRemoval = scope == MessageActions.FOR_YOU || scope == MessageActions.FROM_DEVICE
                ? scope : MessageActions.NO_REMOVAL;
        fillOverlay();
    }

    private void sealedPinAnswered(long generation, boolean may) {
        if (!may || generation != optionGeneration || overlay == null || !current() || confirmingUnsend) return;
        heldSealedPin = true;
        fillOverlay();
    }

    /** The held message, while the overlay a press came from is open over the rows on screen. */
    private NativeInbox.Message heldFor(long generation) {
        if (generation != optionGeneration || overlay == null || !current() || confirmingUnsend
                || !displayed.active().rows.contains(choosing)) return null;
        return choosing;
    }

    private void act(long generation, MessageActions.Action chosen) {
        NativeInbox.Message message = heldFor(generation);
        if (message == null) return;
        switch (chosen) {
            case REPLY:
                if (!canReactTo(message)) return;
                dismissOptions(false);
                sendBar.startReply(message);
                return;
            case EDIT:
                dismissOptions(false);
                sendBar.startEdit(message.id, message.body);
                return;
            case UNSEND:
                // Nothing goes out yet: the second press is on the question this opens.
                confirmingUnsend = true;
                overlay.confirmUnsend();
                return;
            default:
                break;
        }
        dismissOptions();
        if (chosen == MessageActions.Action.REMOVE_FOR_YOU || chosen == MessageActions.Action.REMOVE_FROM_DEVICE) {
            controller.release(message.id);
        }
        switch (chosen) {
            case COPY:
                if (!MessageActions.copiesText(message.kind, message.body) && features.canCopyFile(message))
                    features.copyFile(message);
                else features.copy(message.body);
                return;
            case SHARE: features.shareText(MessageActions.shareText(message.body, message.card)); return;
            case FORWARD: features.forward(message); return;
            case COPY_LINK: features.copy(message.card.url); return;
            case REMIND: features.remind(message); return;
            case BUMP: if (sendBar != null) sendBar.bump(message.threadId, message.id); return;
            case PIN: features.pinMessage(message, true); return;
            case UNPIN: features.pinMessage(message, false); return;
            case REMOVE_FOR_YOU: features.removeMessage(message, false); return;
            case REMOVE_FROM_DEVICE: features.removeMessage(message, true); return;
            default:
        }
    }

    private void unsendHeld(long generation) {
        if (generation != optionGeneration || !confirmingUnsend || !current()
                || !displayed.active().rows.contains(choosing)) return;
        if (sendBar.unsend(choosing.threadId, choosing.id)) dismissOptions();
    }

    private void sendReaction(long generation, String emoji) {
        NativeInbox.Message message = heldFor(generation);
        if (message == null) return;
        dismissOptions();
        sendBar.react(message.threadId, message.id, emoji);
    }

    private void pickReaction(long generation) {
        NativeInbox.Message message = heldFor(generation);
        if (message == null) return;
        dismissOptions();
        long opened = reactionGeneration(message);
        if (opened < 0 || features == null) return;
        features.pickEmoji(emoji -> {
            if (reactionGeneration(message) != opened || emoji == null || EmojiText.count(emoji) != 1) return;
            sendBar.react(message.threadId, message.id, emoji.equals(message.myReaction) ? "" : emoji);
        });
    }

    /** The held message in newly read rows, when nothing it offers changed and nothing newer arrived. */
    private NativeInbox.Message heldAgain(List<NativeInbox.Message> next) {
        if (next.isEmpty() || !next.get(0).id.equals(heldNewest)) return null;
        for (NativeInbox.Message row : next) {
            if (!row.id.equals(choosing.id)) continue;
            boolean same = row.kind == choosing.kind && !row.unsent && row.edited == choosing.edited
                    && row.pinned == choosing.pinned
                    && Objects.equals(row.body, choosing.body) && Objects.equals(row.myReaction, choosing.myReaction)
                    && Objects.equals(row.card == null ? null : row.card.url,
                            choosing.card == null ? null : choosing.card.url);
            return same ? row : null;
        }
        return null;
    }

    private MessageOverlay.Held heldRow(long generation) {
        return generation == optionGeneration && choosing != null ? shownRow(choosing.id) : null;
    }

    private MessageOverlay.Held shownRow(String id) {
        for (int i = 0; i < rows.getChildCount(); i++) {
            View row = rows.getChildAt(i);
            List<View> parts = row == null ? null : adapter.heldParts(row, id);
            if (parts != null) return new MessageOverlay.Held(row, parts);
        }
        return null;
    }

    /** Hiding the composer would move the list under the overlay, so it only goes out of sight. */
    private void keepComposerPlace() {
        if (composerCovered && composerView != null) composerView.setVisibility(View.INVISIBLE);
    }

    /** Puts a screen reader back on the message the overlay was for. */
    private void focusMessage(String id) {
        screen.post(() -> {
            MessageOverlay.Held now = disposed ? null : shownRow(id);
            if (now == null) return;
            for (View part : now.parts) {
                if (part.getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_NO) continue;
                part.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null);
                return;
            }
        });
    }

    private void choose(long generation, int choice) {
        if (optionGeneration != generation || !current() || choosing == null) return;
        NativeInbox.Message row = choosing;
        dismissOptions();
        controller.changeActivity(displayed, row, choice);
    }

    private boolean dismissOptions() { return dismissOptions(true); }

    /** Closes whatever a long press opened. {@code returnFocus} is false when the composer takes it instead. */
    private boolean dismissOptions(boolean returnFocus) {
        if (choosing == null) return false;
        String held = choosing.id;
        choosing = null;
        confirmingUnsend = false;
        optionGeneration++;
        options.setVisibility(View.GONE);
        options.removeAllViews();
        MessageOverlay open = overlay;
        overlay = null;
        if (open != null) {
            ViewGroup over = (ViewGroup) open.getParent();
            if (features != null) features.fadeOut(over, open); else over.removeView(open);
            screen.setImportantForAccessibility(screenAccessibility);
            if (features != null) features.dim(false);
        }
        composerCovered = false;
        if (sendBar != null) sendBar.choosing(false);
        if (composer != null) composition.setVisibility(View.VISIBLE);
        rows.checkAfterLayout();
        placeButton();
        if (open != null && returnFocus) focusMessage(held);
        return true;
    }

    private void detachComposer() {
        if (composer == null) return;
        hideKeyboard();
        Composer previous = composer;
        composer = null;
        previous.detach();
        composition.removeAllViews();
        composition.setVisibility(View.GONE);
    }

    void flushDraft() {
        if (composer != null) composer.flush();
    }

    /** A fresh EditText per conversation prevents delayed IME input reaching a new binding. */
    private final class Composer {
        final NativeInboxEditor model;
        final EditText input = new EditText(context);
        final TextView queue, notice;
        final LinearLayout choices = new LinearLayout(context);
        final LinearLayout quote = new LinearLayout(context);
        private Reply shownReply;
        private TextView clearReply;
        private TextView primary, secondary;
        final Runnable observer = this::renderEditor;
        final Runnable save = this::flush;
        private boolean changingText, typing;
        private Pending removing, shownRemoval;
        private Error shownError;
        private boolean shownCheck, shownValid;
        private long choiceGeneration;
        private HistoryPosition opening;

        Composer(NativeInboxEditor editor) {
            model = editor;
            opening = model.loaded() ? null : controller.historyPosition(displayed);
            notice = label("", 14, palette.muted, false);
            notice.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            notice.setPadding(dp(16), dp(4), dp(16), 0);
            composition.addView(notice);
            composition.addView(choices);
            quote.setVisibility(View.GONE);
            quote.setPadding(dp(16), 0, dp(4), 0);
            quote.setGravity(Gravity.CENTER_VERTICAL);
            composition.addView(quote);

            LinearLayout bar = new LinearLayout(context);
            bar.setGravity(Gravity.CENTER_VERTICAL);
            bar.setPadding(dp(16), dp(8), dp(4), dp(8));
            input.setHint("Write a message");
            input.setSaveEnabled(false);
            input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
            input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                    | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
            input.setImeOptions(EditorInfo.IME_ACTION_NONE
                    | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            input.setMaxLines(4);
            input.setMinHeight(dp(48));
            input.setTextSize(16);
            input.setTextColor(palette.ink);
            input.setHintTextColor(palette.muted);
            GradientDrawable background = new GradientDrawable();
            background.setColor(palette.surface);
            background.setCornerRadius(dp(24));
            input.setBackground(background);
            input.setPadding(dp(16), dp(12), dp(16), dp(12));
            input.addTextChangedListener(NativeInputCallbacks.watcher(this::changed, null));
            bar.addView(input, new LinearLayout.LayoutParams(0, -2, 1));
            queue = action("Queue", () -> {
                if (current() && removing == null && model.canQueue()) model.queue();
            });
            queue.setContentDescription("Queue unsent message on this device");
            bar.addView(queue);
            composition.addView(bar);
        }

        void attach() {
            composition.setVisibility(View.VISIBLE);
            model.attach(observer);
        }

        void detach() {
            input.removeCallbacks(save);
            rememberSelection();
            model.detach(observer);
            input.setEnabled(false);
            queue.setEnabled(false);
        }

        boolean current() {
            return composer == this && sameRoute(controller.state());
        }

        private void rememberSelection() {
            if (model.loaded() && model.text().contentEquals(input.getText())) {
                model.select(input.getSelectionStart(), input.getSelectionEnd());
            }
        }

        void flush() {
            input.removeCallbacks(save);
            if (!current()) return;
            rememberSelection();
            model.flush();
        }

        private void changed() {
            if (changingText || !current() || !model.loaded() || !input.isEnabled()) return;
            removing = null;
            typing = true;
            try {
                model.edit(input.getText().toString());
            } finally {
                typing = false;
            }
            input.removeCallbacks(save);
            if (model.valid() && !input.postDelayed(save, 250)) flush();
        }

        void confirmRemoval(Pending item) {
            if (!current() || !model.pending().contains(item) || !model.canRemove()) return;
            dismissOptions();
            removing = item;
            hideKeyboard();
            renderEditor();
        }

        void startReply(Reply target) {
            rememberSelection();
            model.replyTo(target);
            if (!current() || !input.isEnabled() || !input.requestFocus()) return;
            InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
            if (keyboard != null) keyboard.showSoftInput(input, InputMethodManager.SHOW_IMPLICIT);
        }

        private void bindReply() {
            Reply target = model.reply();
            if (target != shownReply) {
                shownReply = target;
                quote.removeAllViews();
                clearReply = null;
                if (target != null) {
                    TextView detail = action("Replying to " + target.sender + "\n" + target.excerpt, () -> {
                        if (current() && model.reply() == target) openReply(target);
                    });
                    detail.setTextSize(14);
                    detail.setTextColor(palette.muted);
                    detail.setTypeface(Typeface.create("sans-serif", Typeface.NORMAL));
                    detail.setPadding(0, dp(8), dp(4), dp(8));
                    detail.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                    detail.setContentDescription("Open original message. " + detail.getText());
                    detail.setMaxLines(2);
                    detail.setEllipsize(TextUtils.TruncateAt.END);
                    detail.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
                    quote.addView(detail, new LinearLayout.LayoutParams(0, -2, 1));
                    clearReply = action("×", () -> {
                        if (current() && choosing == null && removing == null && model.reply() == target
                                && model.canReply()) model.replyTo(null);
                    });
                    clearReply.setContentDescription("Cancel reply");
                    clearReply.setTextSize(22);
                    clearReply.setPadding(dp(16), dp(11), dp(16), dp(11));
                    quote.addView(clearReply);
                }
            }
            quote.setVisibility(target != null && removing == null ? View.VISIBLE : View.GONE);
            if (clearReply != null) clearReply.setEnabled(model.canReply());
        }

        boolean cancelRemoval() {
            if (removing == null) return false;
            removing = null;
            renderEditor();
            return true;
        }

        // Retire the pair when its meaning changes. In particular, a delayed Retry
        // must never accept a conflict discovered by the first tap.
        private void bindChoices(Pending item) {
            if (primary != null && shownRemoval == item && shownError == model.error()
                    && shownCheck == model.needsCheck() && shownValid == model.valid()) return;
            if (primary != null) {
                showAction(primary, false);
                showAction(secondary, false);
                choices.removeAllViews();
            }
            shownRemoval = item;
            shownError = model.error();
            shownCheck = model.needsCheck();
            shownValid = model.valid();
            long generation = ++choiceGeneration;
            primary = action(item == null ? "Retry" : "Remove now", () -> {
                if (generation != choiceGeneration || !primary.isEnabled()
                        || !current() || model.busy() || removing != item) return;
                if (item != null) {
                    if (!model.canRemove()) return;
                    removing = null;
                    model.remove(item);
                } else if (model.error() == Error.CONFLICT) model.keepMine();
                else model.retry();
            });
            secondary = action(item == null ? "Use saved" : "Cancel", () -> {
                if (generation != choiceGeneration || !secondary.isEnabled()
                        || !current() || model.busy() || removing != item) return;
                if (item != null) cancelRemoval();
                else if (model.error() != Error.NONE || !model.valid()) model.useSaved();
            });
            choices.addView(primary, new LinearLayout.LayoutParams(0, -2, 1));
            choices.addView(secondary, new LinearLayout.LayoutParams(0, -2, 1));
        }

        HistoryPosition capture(int index, int top) {
            // A missing pending row can put the provisional list at the end until
            // the local read completes. A scroll to older text takes precedence.
            return rows.atEnd() ? opening : adapter.capture(index, top);
        }

        private void renderEditor() {
            if (!current()) return;
            if (model.leaving() && model.canLeave()) {
                saveViewport();
                if (model.destination() == NativeInboxEditor.Destination.FIND) {
                    controller.findInConversation(controller.state());
                } else controller.back();
                return;
            }
            if (!typing && !model.text().contentEquals(input.getText())) {
                changingText = true;
                try {
                    input.setText(model.text());
                    input.setSelection(model.selectionStart(), model.selectionEnd());
                } finally {
                    changingText = false;
                }
            }
            if (adapter.pending() != model.pending()) {
                HistoryPosition anchor = capture(rows.visiblePosition(), rows.visibleTop());
                adapter.submit(displayed.screen, displayed.history.rows, null, model.pending());
                restoreHistory(anchor);
            }
            if (model.loaded()) opening = null;
            boolean failed = model.error() != Error.NONE;
            if (failed || removing != null && !model.pending().contains(removing)) removing = null;
            bindChoices(removing);
            bindReply();
            boolean confirm = removing != null;
            boolean conflict = model.error() == Error.CONFLICT;
            boolean enabled = !confirm && !model.leaving() && model.canQueue();
            queue.setEnabled(enabled);
            queue.setTextColor(enabled ? palette.link : palette.muted);
            input.setEnabled(model.loaded() && !model.leaving());
            String message = "";
            if (confirm) message = "Remove this unsent message from this device?";
            else if (conflict) message = "The saved draft changed. Which version should you keep?";
            else if (failed && model.needsCheck()) message = "Couldn’t check whether the change was saved.";
            else if (failed && !model.loaded()) message = "Couldn’t load the draft or unsent messages.";
            else if (failed && model.queueing()) message = "Couldn’t queue the message on this device.";
            else if (failed && model.removing()) message = "Couldn’t remove the unsent message.";
            else if (failed) message = "Couldn’t save this draft.";
            else if (!model.valid()) message = "Shorten or correct this text to save it.";
            else if (model.leaving()) message = "Saving changes…";
            else if (model.needsCheck()) message = "Checking saved changes…";
            else if (!model.loaded()) message = "Loading draft…";
            else if (model.pending().size() >= NativeInboxCompose.LIMIT) {
                message = "Remove an unsent message to queue another.";
            }
            if (!message.contentEquals(notice.getText())) notice.setText(message);
            notice.setVisibility(message.isEmpty() ? View.GONE : View.VISIBLE);
            if (failed) primary.setText(conflict ? "Keep mine" : model.needsCheck() ? "Check again" : "Retry");
            showAction(primary, !model.busy() && (confirm || failed && (!conflict || model.valid())));
            boolean allowRevert = model.loaded() && !model.needsCheck() && (failed || !model.valid());
            showAction(secondary, !model.busy() && (confirm || allowRevert));
            Reply requested = model.takeRequestedReply();
            if (requested != null) startReply(requested);
        }
    }

    private String notice(State state, NativeInboxController.Pane pane, boolean invalid) {
        boolean searching = state.screen == Screen.SEARCH;
        if (state.loading && !(readOnly && pane.loaded)) return searching ? "Searching…" : "Loading messages…";
        if (invalid) return "Try a shorter search or change the text.";
        if (pane.error != NativeInbox.Error.NONE) return "Couldn’t read your messages.";
        if (searching) {
            if (!state.submitted) return state.searchThreadId == null
                    ? "Search your messages."
                    : "Search this conversation.";
            int chats = 0;
            for (NativeInbox.Message row : pane.rows) if (row.serverMatch == NativeInbox.Message.MATCH_CHAT) chats++;
            int count = pane.rows.size() - chats;
            ServerSearch server = state.server;
            boolean more = pane.nextCursor != null;
            if (server != null) {
                switch (server.status) {
                    case PENDING:
                        return count == 0 ? "Searching older messages…"
                                : count + " matches shown · Searching older messages…";
                    case FAILED:
                        return !server.hits.isEmpty() ? "Couldn’t load more matches"
                                : "Couldn’t search older messages";
                    default: more |= server.canLoadMore();
                }
            }
            if (count == 0) return chats == 0 ? "No matching messages." : "";
            if (more) return count + " matches shown · More available";
            return count == 1 ? "1 matching message" : count + " matching messages";
        }
        if (state.screen == Screen.THREADS && state.list != ThreadList.CHATS) {
            return pane.loaded && pane.rows.isEmpty() ? state.list.empty : "";
        }
        boolean filtering = state.screen == Screen.THREADS && NativeInboxController.hasQueryText(state.query);
        if (readOnly && filtering && pane.loaded) {
            if (pane.rows.isEmpty()) return "No matching chats.";
            return "";
        }
        if (pane.loaded && pane.rows.isEmpty()) {
            if (readOnly && state.screen == Screen.HISTORY) return NativeWebInbox.EMPTY + ".";
            if (!filtering && readOnly && features != null) {
                String line = features.connectionLine();
                return line.isEmpty() ? "No chats yet" : line.startsWith("Connecting") ? "Loading your chats…"
                        : "Your chats show here once you’re connected.";
            }
            if (!filtering) return "No local messages are available.";
            return pane.nextCursor != null ? "No matches yet. Load older pages to keep searching."
                    : "No matching threads.";
        }
        if (filtering && pane.nextCursor != null) {
            return "Showing matches from loaded pages. Load older to search more.";
        }
        return "";
    }

    private static final class InboxList extends ListView implements ListStage.Place {
        private boolean keepsEnd;
        /** How many rows the last layout had. */
        private int laidOut = -1;
        private int pendingPosition = -1;
        private int pendingTop;
        private boolean pendingEnd;
        private int pendingMatch = -1;
        private Runnable onVisible;
        private Runnable onEdge, onPlace, onTouch, onCover;
        private PullRefresh pull;
        private GroundHold ground;
        private boolean holds;
        /** The mark on the row under a finger, while an open chat goes without it. */
        private Drawable lit;
        private boolean posted;
        /**
         * While a finger rests on a row the rows stay as they are: a new message would otherwise end a long
         * press half way, or put another chat under a tap. Never longer than this.
         */
        private static final long REST_MS = 1000;
        private boolean resting, owed;
        /** How long the way to the newest message is drawn, and how much of the screen it fills at most. */
        private static final long FALL_MS = 250;
        private static final float FALL_SHARE = 0.6f;
        private ValueAnimator falling;
        private float restX, restY;
        private int restWidth, restHeight;
        private final Runnable letGo = this::letGo;
        private final Runnable check = () -> {
            posted = false;
            if (!hasWindowFocus() || !isShown()) return;
            if (onVisible != null) onVisible.run();
            if (onEdge != null) onEdge.run();
            if (onPlace != null) onPlace.run();
        };

        InboxList(Context context) { super(context); }

        private void rest(MotionEvent event) {
            removeCallbacks(letGo);
            resting = true;
            restX = event.getX();
            restY = event.getY();
            restWidth = getWidth();
            restHeight = getHeight();
            postDelayed(letGo, REST_MS);
        }

        /** Lays out what came in while a finger rested. */
        void letGo() {
            if (!resting) return;
            removeCallbacks(letGo);
            resting = false;
            if (owed) requestLayout();
            owed = false;
        }

        void watchHead(Runnable observer) {
            onVisible = observer;
            if (observer != null) checkAfterLayout();
        }

        void watchEdges(Runnable observer) { onEdge = observer; }

        void watchGround(Runnable held) { ground = new GroundHold(this, held); }

        /** Marks no row under a finger: a message is no wider than its bubble. It takes the room the usual mark does. */
        private Drawable unlit() {
            lit = getSelector();
            return new GradientDrawable() {
                @Override public boolean getPadding(android.graphics.Rect padding) {
                    return lit != null ? lit.getPadding(padding) : super.getPadding(padding);
                }
            };
        }

        /** Whether the rows are an open chat, whose ground can be held. */
        void holds(boolean value) {
            if (value != holds) setSelector(value ? unlit() : lit);
            holds = value;
            if (!value && ground != null) ground.end();
        }

        /** Runs when another window comes over the list, or the screen goes away. */
        void watchCover(Runnable cover) { onCover = cover; }

        /** {@code place} runs after each layout or scroll, {@code touch} when a finger comes down. */
        void watchPlace(Runnable place, Runnable touch) {
            onPlace = place;
            onTouch = touch;
        }

        /** Whether the whole row is on screen. */
        boolean shows(int index) {
            if (pendingPosition >= 0 || index < getFirstVisiblePosition() || index > getLastVisiblePosition()) {
                return false;
            }
            View child = getChildAt(index - getFirstVisiblePosition());
            return child != null && child.getTop() >= getListPaddingTop()
                    && child.getBottom() <= getHeight() - getListPaddingBottom();
        }

        /** Whether the list ends on screen, or within {@code slack} of it. */
        boolean nearEnd(int slack) {
            if (getCount() == 0 || pendingEnd || pendingPosition >= 0 || falling != null) return atEnd();
            View last = getChildAt(getChildCount() - 1);
            return last != null && getLastVisiblePosition() == getCount() - 1
                    && last.getBottom() <= getHeight() - getListPaddingBottom() + slack;
        }

        void glide(int position, int top) {
            stopFall();
            cancelPosition();
            smoothScrollToPositionFromTop(position, top);
        }

        /**
         * Goes to the end, and lets the last stretch slide in. The list is there at once and is only drawn from
         * further up, so the way takes equally long from anywhere, and a finger stops it where it is.
         */
        void fallToEnd() {
            int most = Math.round(getHeight() * FALL_SHARE), way = most;
            if (pendingPosition < 0 && getChildCount() > 0 && getLastVisiblePosition() == getCount() - 1) {
                way = Math.min(most, getChildAt(getChildCount() - 1).getBottom()
                        - getHeight() + getListPaddingBottom());
            }
            followEnd();
            if (way <= 0 || !ValueAnimator.areAnimatorsEnabled()) return;
            int length = way;
            ValueAnimator fall = ValueAnimator.ofFloat(0, 1);
            falling = fall;
            fall.setDuration(FALL_MS);
            fall.setInterpolator(share -> 1 - (1 - share) * (1 - share) * (1 - share));
            int[] gone = {0};
            fall.addUpdateListener(animation -> {
                if (falling != fall) return;
                int now = Math.round(length * (Float) animation.getAnimatedValue());
                scrollListBy(now - gone[0]);
                gone[0] = now;
                if (animation.getAnimatedFraction() < 1) return;
                falling = null;
                // A message or a picture may have come in on the way.
                if (!atEnd()) followEnd();
            });
            getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
                @Override public boolean onPreDraw() {
                    if (falling == fall && pendingPosition >= 0) return true;
                    getViewTreeObserver().removeOnPreDrawListener(this);
                    if (falling != fall) return true;
                    scrollListBy(-length);
                    fall.start();
                    return true;
                }
            });
        }

        /** Ends the momentum of a scroll. What was tapped lies over the list, so no finger came down on it. */
        void stopFling() { smoothScrollBy(0, 0); }

        private void stopFall() {
            ValueAnimator fall = falling;
            falling = null;
            if (fall != null) fall.cancel();
        }

        @Override protected void onDetachedFromWindow() {
            stopFall();
            super.onDetachedFromWindow();
        }

        private void checkAfterLayout() {
            if ((onVisible != null || onEdge != null || onPlace != null) && !posted) posted = post(check);
        }

        boolean visibleEndOf(int index) {
            if (pendingPosition >= 0 || index < getFirstVisiblePosition() || index > getLastVisiblePosition()) {
                return false;
            }
            View child = getChildAt(index - getFirstVisiblePosition());
            return child != null && child.getBottom() > getListPaddingTop()
                    && child.getBottom() <= getHeight() - getListPaddingBottom();
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (focused) checkAfterLayout();
            else {
                if (ground != null) ground.end();
                if (onCover != null) onCover.run();
            }
        }

        @Override protected void onScrollChanged(int x, int y, int oldX, int oldY) {
            super.onScrollChanged(x, y, oldX, oldY);
            if (ground != null) ground.moved(android.os.SystemClock.uptimeMillis());
            checkAfterLayout();
        }

        @Override public void put(int row, int top) { restorePosition(row, top); }

        @Override public boolean moves() { return pendingPosition >= 0; }

        int visiblePosition() {
            return pendingPosition >= 0 ? pendingPosition : getFirstVisiblePosition();
        }

        int visibleTop() {
            if (pendingPosition >= 0) return pendingTop;
            View first = getChildAt(0);
            // setSelectionFromTop adds list padding, including the selector inset.
            return first == null ? 0 : first.getTop() - getListPaddingTop();
        }

        void restorePosition(int position, int top) {
            stopFall();
            pendingMatch = -1;
            pendingEnd = false;
            pendingPosition = position;
            pendingTop = top;
            requestLayout();
        }

        void followEnd() {
            restorePosition(getCount() - 1, 0);
            pendingEnd = true;
        }

        private void cancelPosition() {
            pendingMatch = -1;
            pendingPosition = -1;
            pendingEnd = false;
        }

        @Override public void setSelectionFromTop(int position, int y) {
            cancelPosition();
            super.setSelectionFromTop(position, y);
        }

        @Override public boolean dispatchTouchEvent(MotionEvent event) {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                stopFall();
                cancelPosition();
                if (onTouch != null) onTouch.run();
                rest(event);
            } else if (resting && (action == MotionEvent.ACTION_POINTER_DOWN || action == MotionEvent.ACTION_MOVE
                    && Math.hypot(event.getX() - restX, event.getY() - restY)
                            > ViewConfiguration.get(getContext()).getScaledTouchSlop())) letGo();
            try {
                if (ground != null && holds && ground.touch(event)) return cancelRows(event);
                return touched(event);
            } finally {
                // The row posts its click; the rows may change only after it ran.
                if (resting && (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL)) post(letGo);
            }
        }

        private boolean touched(MotionEvent event) {
            PullRefresh.Touch pulling = pull == null ? PullRefresh.Touch.PASS : pull.touch(event);
            if (pulling == PullRefresh.Touch.PASS) return super.dispatchTouchEvent(event);
            if (pulling == PullRefresh.Touch.CLAIMED) {
                // The row under the finger lets go, so that a pull never opens or holds it.
                return cancelRows(event);
            }
            return true;
        }

        private boolean cancelRows(MotionEvent event) {
            MotionEvent cancel = MotionEvent.obtain(event);
            cancel.setAction(MotionEvent.ACTION_CANCEL);
            try { super.dispatchTouchEvent(cancel); } finally { cancel.recycle(); }
            return true;
        }

        boolean atEnd() {
            // On its way there counts, for the arrow and for the place that is kept.
            return falling != null || atEnd(getHeight());
        }

        private boolean atEnd(int height) {
            if (getCount() == 0 || pendingEnd) return true;
            if (pendingPosition >= 0) return pendingPosition == getCount() - 1 && pendingTop >= 0;
            View last = getChildAt(getChildCount() - 1);
            return last != null && getLastVisiblePosition() == getCount() - 1
                    && last.getBottom() <= height - getListPaddingBottom();
        }

        @Override protected void onSizeChanged(int w, int h, int oldw, int oldh) {
            // The keyboard and multiline input can change the available height.
            // Evaluate the previous bottom while the old children are still present.
            boolean follow = isStackFromBottom() && oldh > 0 && pendingPosition < 0
                    && getCount() > 0 && atEnd(oldh);
            super.onSizeChanged(w, h, oldw, oldh);
            if (follow) followEnd();
        }

        void keepMatch(int position) { pendingMatch = position; }

        /** A chat that is not opened at one message stays at its end when a row there grows. */
        void keepsEnd(boolean value) { keepsEnd = value; }

        boolean includesMatch(int position) {
            if (pendingPosition >= 0) return pendingMatch == position;
            if (position <= getFirstVisiblePosition() || position > getLastVisiblePosition()) return false;
            View hit = getChildAt(position - getFirstVisiblePosition());
            return hit != null && hit.getTop() >= getListPaddingTop() && visibleEndOf(position);
        }

        @Override protected void layoutChildren() {
            if (resting && getChildCount() > 0 && getWidth() == restWidth && getHeight() == restHeight) {
                owed = true;
                return;
            }
            // The selector padding is now measured and a change in height has already
            // captured the old pane's first row. Apply the new pane's anchor once.
            boolean end = pendingEnd;
            int match = pendingMatch;
            // A picture that has loaded makes its row taller. The children still have their old places here.
            boolean stay = keepsEnd && !end && pendingPosition < 0 && match < 0 && getChildCount() > 0
                    && getCount() == laidOut && atEnd(getHeight());
            pendingMatch = -1;
            pendingEnd = false;
            if (pendingPosition >= 0 && pendingPosition < getCount()) {
                int position = pendingPosition;
                pendingPosition = -1;
                setSelectionFromTop(position, pendingTop);
            }
            super.layoutChildren();
            // Preserve the first row and offset when both still fit. If the new
            // window clips a previously visible match, reveal that row once.
            if (match >= 0 && match < getCount() && !visibleEndOf(match)) {
                setSelectionFromTop(match, 0);
                super.layoutChildren();
            }
            if (stay && !atEnd(getHeight())) {
                setSelectionFromTop(getCount() - 1, 0);
                super.layoutChildren();
                end = true;
            }
            laidOut = getCount();
            // A single long bubble can exceed a screen. Align the end only when
            // following latest, never when an exact search hit was requested.
            if (end && getChildCount() > 0 && getLastVisiblePosition() == getCount() - 1) {
                View last = getChildAt(getChildCount() - 1);
                int available = getHeight() - getListPaddingTop() - getListPaddingBottom();
                if (available > 0 && last.getHeight() > available) {
                    setSelectionFromTop(getCount() - 1, available - last.getHeight());
                    super.layoutChildren();
                }
            }
            checkAfterLayout();
        }
    }

    private boolean atNewest() {
        if (disposed) return false;
        if (displayed.screen == Screen.HISTORY) return rows.atEnd();
        return adapter.getCount() == 0 || rows.visiblePosition() == 0 && rows.visibleTop() >= 0;
    }

    private void loadMore() {
        if (current() && more.isEnabled()) controller.loadMore(displayed.screen);
    }

    private void retryOrRefresh() {
        if (!current() || !retry.isEnabled()) return;
        if (displayed.active().error != NativeInbox.Error.NONE) controller.retry();
        else if (displayed.screen == Screen.SEARCH && displayed.server != null
                && displayed.server.status == ServerSearch.Status.FAILED) askServer();
        else if (olderRefused()) {
            older = askOlder(0);
            showNotice();
        }
        else if (displayed.selectedMessageId != null && aroundState() == NativeHistory.FAILED) {
            around = null;
            fillAround();
        }
        else controller.refreshUpdates(displayed, null);
    }

    private void loadNewer() {
        if (current() && newer.isEnabled()) controller.loadNewerHistory();
    }

    private void returnToMatch() {
        if (!current() || !match.isEnabled()) return;
        int index = displayed.history.newerCount;
        rows.restorePosition(adapter.receivedPosition(index), 0);
        controller.setViewportAnchor(Screen.HISTORY, index, 0);
    }

    // Capture only at navigation and recreation boundaries. Scrolling should not
    // queue a UI update for each pixel of movement.
    private void saveViewport() {
        State state = controller.state();
        // Submitting identical text can retire the list before the loading state renders.
        if (!sameRoute(state) || !query(displayed).equals(query(state)) || !state.active().loaded
                || (rows.pendingPosition < 0 && rows.getChildAt(0) == null)) return;
        int old = rows.visiblePosition();
        if (old < 0 || old >= adapter.getCount()) return;
        int position = adapter.receivedIndex(old) + state.active().newerCount - displayed.active().newerCount;
        if (state.screen == Screen.HISTORY && state.selectedMessageId == null) {
            if (displayed.history.rows == state.history.rows || position < 0
                    || position < state.history.rows.size() && adapter.getItem(old) == state.history.rows.get(position)) {
                HistoryPosition anchor = composer != null ? composer.capture(old, rows.visibleTop())
                        : rows.atEnd() ? null : adapter.capture(old, rows.visibleTop());
                controller.saveHistoryPosition(state, anchor);
            }
            return;
        }
        // A page can be committed before its render. Translate only a row that
        // survived the read, never a stale row from a repeated search.
        if (position >= 0 && position < state.active().rows.size()
                && adapter.getItem(old) == state.active().rows.get(position)) {
            controller.setViewportAnchor(displayed.screen, position, rows.visibleTop());
        }
    }

    NativeInboxController.SavedState saveState() {
        flushDraft();
        boolean visible = sameRoute(controller.state()) && displayed.selectedMessageId != null
                && !displayed.history.rows.isEmpty()
                && rows.includesMatch(adapter.receivedPosition(displayed.history.newerCount));
        saveViewport();
        return controller.saveState(visible);
    }

    private void findInConversation() {
        if (!current() || !find.isEnabled() || displayed.screen != Screen.HISTORY
                || displayed.selectedMessageId != null || displayed.searchThreadId != null) return;
        hideKeyboard();
        dismissOptions();
        if (composer != null && composer.current()) {
            if (composer.model.leaving()) return;
            composer.cancelRemoval();
            if (waitForDraft(NativeInboxEditor.Destination.FIND)) return;
        }
        saveViewport();
        controller.findInConversation(displayed);
    }

    private boolean waitForDraft(NativeInboxEditor.Destination destination) {
        if (composer.model.canLeave()) return false;
        composer.input.removeCallbacks(composer.save);
        composer.rememberSelection();
        composer.model.requestExit(destination);
        return true;
    }

    /** Opens a folder list over the chat list, from Menu. Ignored on any other screen. */
    /** New message, looking for {@code name}, or for no one yet when it is empty. */
    void compose(String name) {
        if (!disposed && features != null && features.canCompose())
            features.compose(name, thread -> { if (!disposed) controller.openThread(thread); });
    }

    void showList(ThreadList list) {
        if (disposed) return;
        saveViewport();
        controller.showList(list);
    }

    void back() {
        if (disposed) return;
        // Before the keyboard goes: losing the focus would close the panel and the same press would leave.
        boolean browsing = recents != null && recents.getVisibility() == View.VISIBLE;
        hideKeyboard();
        if (browsing) {
            searchInUse = false;
            showRecents();
            return;
        }
        if (dismissOptions() || closePreview(true)) return;
        if (sendBar != null && (sendBar.closePanel() || sendBar.cancelMode())) return;
        if (composer != null && composer.current()) {
            if (composer.cancelRemoval()) return;
            if (waitForDraft(NativeInboxEditor.Destination.BACK)) return;
        }
        State state = controller.state();
        // A search in the chat list ends before the app is left.
        if (state.screen == Screen.THREADS && sameRoute(state) && search.length() > 0) {
            searchInUse = false;
            search.clearFocus();
            search.setText("");
            return;
        }
        if (tabbed && controller.menuTab() && state.screen == Screen.THREADS && state.list == ThreadList.CHATS) {
            showChats();
            return;
        }
        if (state.screen == Screen.THREADS && state.list == ThreadList.CHATS || only != null
                && state.screen == Screen.HISTORY && state.selectedMessageId == null && state.searchThreadId == null)
            onExit.run();
        else {
            saveViewport();
            controller.back();
        }
    }

    /** The line under the heading: the read-only note, or the sending note while the send bar is up. */
    private void callFromHeader(boolean video) {
        if (displayed != null && current() && displayed.screen == Screen.HISTORY && features != null) {
            features.call(displayed.selectedThreadId, video);
        }
    }

    /** While a theme is drawn, a bubble that moved is drawn again before the frame goes out. */
    private void follow(boolean on) {
        if (on == following) return;
        following = on;
        if (on) rows.getViewTreeObserver().addOnPreDrawListener(follow);
        else rows.getViewTreeObserver().removeOnPreDrawListener(follow);
    }

    private void applyTheme(String thread) {
        if (disposed || features == null) return;
        int accent = features.accent(thread);
        ThemeLook look = thread == null ? null : features.look(thread);
        // The open chat goes over into its new colors. Another chat comes with its page.
        Runnable go = thread != null && thread.equals(wearing) && entering == null
                && (look != worn || accent != adapter.accent) ? features.leave(screen, 0) : null;
        wearing = thread;
        worn = look;
        adapter.accent = accent;
        adapter.look(look);
        follow(look != null);
        Drawable behind = thread == null ? null : features.backdrop(thread);
        adapter.backdrop = behind != null;
        if (behind != backdrop) {
            backdrop = behind;
            rows.setBackground(behind);
        }
        adapter.notifyDataSetChanged();
        int text = look == null ? palette.legible(accent) : look.barKeys;
        int ground = look == null ? palette.background : look.bar;
        if (look == null) topBar.setBackground(null);
        else topBar.setBackgroundColor(ground);
        if (ground != barGround) headerDot = null;
        barGround = ground;
        heading.setTextColor(look == null ? palette.ink : look.barInk);
        banner.setTextColor(look == null ? palette.banner : look.barLine);
        if (chatStart != null) chatStart.ink(startInk(), palette);
        wearBars();
        if (sendBar != null) {
            sendBar.wear(look);
            sendBar.setAccent(look == null ? text : look.boxKeys);
            sendBar.setQuickEmoji(thread == null ? null : features.quickEmoji(thread));
        }
        back.setTextColor(text);
        find.setTextColor(text);
        chatMenu.setTextColor(text);
        chatCall.setTextColor(text);
        chatVideo.setTextColor(text);
        if (compose != null) compose.setTextColor(text);
        features.styleHeader(back, find, chatCall, chatVideo, chatMenu);
        features.styleListHeader(compose);
        if (go != null) go.run();
    }

    private void wearBars() {
        if (features == null || displayed == null) return;
        features.wear(displayed.screen == Screen.HISTORY && displayed.selectedThreadId != null
                ? features.look(displayed.selectedThreadId) : null, sendBar != null && sendBar.visible());
    }

    private int startInk() {
        ThemeLook look = backdrop == null || displayed == null || displayed.selectedThreadId == null ? null
                : features.look(displayed.selectedThreadId);
        return look == null ? 0 : look.groundInk;
    }

    /** Refresh presentation on the existing pane. Keep its editor and scroll anchor. */
    void refreshAppearance() {
        if (disposed || features == null || displayed == null) return;
        String thread = displayed.screen == Screen.HISTORY ? displayed.selectedThreadId : null;
        features.invalidateAvatars();
        showHeaderPicture(thread);
        applyTheme(thread);
    }

    /** Pictures that failed while encrypted chats were not connected are asked for again. */
    void refreshPictures() {
        if (disposed || features == null || !features.retryPictures()) return;
        if (displayed != null && displayed.screen == Screen.HISTORY) adapter.notifyDataSetChanged();
    }

    /** The initial the chat list shows, then the chat's picture over it where there is one. */
    private void showHeaderPicture(String thread) {
        if (features == null) return;
        String title = heading.getText().toString();
        Drawable initial = null;
        if (thread != null && !title.isEmpty()) {
            initial = new InitialDrawable(NativeInboxAdapter.avatarColor(thread), NativeInboxAdapter.initial(title));
            initial.setBounds(0, 0, dp(FACE_DP), dp(FACE_DP));
        }
        face.setVisibility(initial == null ? View.GONE : View.VISIBLE);
        face.setCompoundDrawablePadding(dp(8));
        face.setCompoundDrawablesRelative(initial, null, null, null);
        features.headerAvatar(face, thread);
    }

    /** Whether the header's title column is wide enough for the status line, with the four chat buttons shown. */
    static boolean statusBesideName(Context context) {
        Configuration screen = context.getResources().getConfiguration();
        return (screen.screenWidthDp - 5 * 48) / Math.max(1f, screen.fontScale) >= 150;
    }

    private List<String> shownChats() {
        if (disposed || displayed == null || adapter == null) return Collections.emptyList();
        if (displayed.screen == Screen.HISTORY) return displayed.selectedThreadId == null
                ? Collections.<String>emptyList() : Collections.singletonList(displayed.selectedThreadId);
        return displayed.screen == Screen.THREADS ? adapter.shownChats(rows) : Collections.<String>emptyList();
    }

    /** From the row above the chats. */
    private void openPerson(String thread) {
        if (!current() || displayed.screen != Screen.THREADS) return;
        hideKeyboard();
        saveViewport();
        controller.openThread(thread);
    }

    /** Who is active, or what they have up, may have changed. */
    void presenceChanged() { if (!disposed) showPresence(); }

    /** The dots, the header's and the row of active people: each changes only where someone did. */
    private void showPresence() {
        if (features == null || adapter == null || displayed == null) return;
        adapter.presence(rows);
        boolean inChat = sendThread != null && displayed.screen == Screen.HISTORY && features.activeNow(sendThread);
        if (inChat && headerDot == null) headerDot = new PresenceDot(barGround, density,
                face.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL, dp(FACE_DP));
        Drawable dot = inChat ? headerDot : null;
        if (face.getForeground() != dot) face.setForeground(dot);
        if (activeRow == null) return;
        List<NativeInbox.Message> active = new ArrayList<>();
        boolean list = displayed.screen == Screen.THREADS && displayed.list == ThreadList.CHATS
                && !NativeInboxController.hasQueryText(displayed.query);
        if (list) {
            for (NativeInbox.Message row : displayed.threads.rows)
                if (features.activePerson(row.threadId)) active.add(row);
        }
        if (!list) features.storiesLeft();
        List<Stories.Person> stories = list ? features.stories() : null;
        // One row or the other: that of stories has the active people in it too.
        activeRow.show(stories == null ? active : Collections.<NativeInbox.Message>emptyList());
        java.util.Map<String, String> names = new java.util.LinkedHashMap<>();
        java.util.Map<String, Integer> minutes = new java.util.HashMap<>();
        if (stories != null) for (NativeInbox.Message row : displayed.threads.rows) {
            int since = features.activePerson(row.threadId) ? 0 : features.activeMinutes(row.threadId);
            if (since < 0 || since == 0 && !features.activePerson(row.threadId)) continue;
            names.put(row.threadId, NativeWebInbox.title(row));
            minutes.put(row.threadId, since);
        }
        storyPeople = stories == null ? Collections.<Stories.Person>emptyList()
                : Stories.row(stories, names, minutes, System.currentTimeMillis() / 1_000);
        storyRow.show(storyPeople, stories != null && features.storiesComing());
    }

    private void showBanner() {
        String text = sendBar != null && sendBar.visible() ? sendBar.notice() : baseBanner;
        if (readOnly && features != null && onChatList()) text = features.connectionLine();
        if (features != null && sendThread != null) {
            String lastActive = features.lastActive(sendThread);
            // In place of the plain word on encryption, which chat info says too: with both, the header
            // would grow a line and shrink again as the person comes and goes.
            if (!lastActive.isEmpty()) text = text.isEmpty() || NativeSendBar.ENCRYPTED_NOTICE.equals(text)
                    ? lastActive : lastActive + " \u00b7 " + text;
            if (features.muted(sendThread)) text += text.isEmpty() ? "Messages muted" : " · Messages muted";
            // Where the chat has a bubble at its end for this, the header does not say it too.
            String[] typers = typingBubble() ? null : features.typing(sendThread);
            if (typers != null) {
                String said = NativeWebInbox.typing(typers);
                text = text.isEmpty() ? said : said + " · " + text;
            }
        }
        String timer = expiry == null || sendThread == null ? null : expiry.line(sendThread);
        if (timer != null) text += text.isEmpty() ? timer : "\n" + timer;
        if (!text.contentEquals(banner.getText())) banner.setText(text);
        banner.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    /** The rows of messages on their way: only at the newest end of the chat they are sent into. */
    private List<NativeSendFlow.Waiting> waiting(State state) {
        if (sendBar == null) return Collections.emptyList();
        boolean here = state.screen == Screen.HISTORY && state.selectedMessageId == null
                && Objects.equals(sendThread, state.selectedThreadId);
        sendBar.drawn(here);
        // A page not read yet cannot say which of them it already holds.
        if (!here || !state.history.loaded) return Collections.emptyList();
        List<NativeInbox.Message> page = state.history.rows;
        sendBar.arrived(page, adapter::mine);
        return sendBar.waiting(id -> {
            for (NativeInbox.Message message : page) if (message.id.equals(id)) return true;
            return false;
        });
    }

    /** A message that never left: only the person sends it again, or lets go of it. */
    private void chooseUnsent(NativeSendFlow.Waiting row) {
        if (disposed || sendBar == null || features == null) return;
        features.askUnsent(row.words, sendBar.canRetry(row) ? () -> sendBar.retry(row) : null, () -> sendBar.discard(row));
    }

    /** A send started, ended or was saved. A reader at the newest end stays there. */
    private void showWaiting() {
        if (disposed || adapter == null || displayed == null) return;
        boolean follow = displayed.screen == Screen.HISTORY && rows.atEnd();
        int before = adapter.getCount();
        if (adapter.waiting(waiting(displayed)) && follow) {
            rows.followEnd();
            if (adapter.getCount() > before) arrived(true);
        }
    }

    /**
     * The send bar belongs to one open conversation on the history screen. A signed-in chat keeps it
     * around a found or quoted message; the local inbox does not.
     */
    private void trackSendBar(State state) {
        if (sendBar == null && features == null) return;
        String wanted = state.screen == Screen.HISTORY
                && (readOnly || state.selectedMessageId == null && state.searchThreadId == null)
                ? state.selectedThreadId : null;
        if (Objects.equals(wanted, sendThread)) return;
        if (features != null && sendThread != null) features.leftChat();
        sendThread = wanted;
        if (features != null && wanted != null) features.opened(wanted);
        if (sendBar != null) { if (wanted == null) sendBar.close(); else sendBar.open(wanted); }
        if (expiry != null) expiry.show(wanted, this::showBanner);
    }

    /** Looks for the outcome of a send in flight. The screen calls it when the session status moves. */
    void refreshSend() {
        if (disposed) return;
        if (features != null) {
            features.statusMoved(this::shownChats);
            showPresence();
        }
        if (sendBar != null) {
            sendBar.refresh();
            if (choosing != null && (optionRoute != sendBar.generation() || optionSend != canReactTo(choosing)))
                dismissOptions();
            keepComposerPlace();
        }
        if (sendThread != null || onChatList()) showBanner();
        showTypingRows();
        boolean follow = displayed != null && displayed.screen == Screen.HISTORY && rows.atEnd();
        if (showTypist() && follow) rows.followEnd();
    }

    /** Whether the open chat shows who types as a bubble: it has messages and is not opened at an older one. */
    private boolean typingBubble() {
        return displayed != null && displayed.screen == Screen.HISTORY && displayed.selectedMessageId == null
                && Objects.equals(sendThread, displayed.selectedThreadId) && !displayed.history.rows.isEmpty();
    }

    /** Puts the typing bubble at the chat's end or takes it away, and says once who started. */
    private boolean showTypist() {
        if (features == null || adapter == null) return false;
        String[] names = sendThread != null && typingBubble() ? features.typing(sendThread) : null;
        NativeInboxAdapter.Typist typist = names == null ? null : new NativeInboxAdapter.Typist(sendThread, names,
                names.length == 0 ? null : senderNamed(displayed.history.rows, names[0]));
        String said = typist == null ? null : typist.said();
        if (said != null && !said.equals(announced)) rows.announceForAccessibility(said);
        announced = said;
        return adapter.typist(typist);
    }

    /** Whom the composer's reply answers. A saved draft keeps no name, so the open messages are asked. */
    String repliedTo(NativeInboxCompose.Reply reply) {
        if (controller.isOwner(reply.sender)) return "yourself";
        if (reply.name != null || displayed == null) return reply.name;
        for (NativeInbox.Message message : displayed.history.rows) {
            // A draft from an earlier run knows the message, not who wrote it.
            boolean written = reply.sender.isEmpty() ? message.id.equals(reply.id)
                    : message.senderId.equals(reply.sender);
            if (written && controller.isOwner(message.senderId)) return "yourself";
            if (written && message.senderName != null) return message.senderName;
        }
        return null;
    }

    /** The one person in these messages with this name, for their picture. Null when none or more than one. */
    private String senderNamed(List<NativeInbox.Message> page, String name) {
        String wanted = name.trim(), found = null;
        if (wanted.isEmpty()) return null;
        for (NativeInbox.Message message : page) {
            if (message.senderName == null || !wanted.equals(message.senderName.trim())
                    || controller.fromOwner(message)) continue;
            if (found != null && !found.equals(message.senderId)) return null;
            found = message.senderId;
        }
        return found;
    }

    /** The list says who is being typed to it. Only the rows that change are drawn again. */
    private void showTypingRows() {
        if (features == null || adapter == null) return;
        String[] found = displayed != null && displayed.screen == Screen.THREADS ? features.typingThreads() : null;
        adapter.typing(found == null ? Collections.emptySet() : new HashSet<>(Arrays.asList(found)), rows);
    }

    void pauseTyping() {
        if (sendBar != null) sendBar.pauseTyping();
    }

    void dispose() {
        if (disposed) return;
        if (features != null) features.dispose();
        follow(false);
        if (expiry != null) expiry.show(null, null);
        if (sendBar != null) sendBar.dispose();
        unlight();
        rows.watchHead(null);
        rows.watchEdges(null);
        rows.watchPlace(null, null);
        rows.watchCover(null);
        search.removeCallbacks(searchPause);
        status.removeCallbacks(searchPoll);
        header.removeCallbacks(dayTurn);
        if (pull != null) pull.done();
        dismissOptions();
        closePreview(true);
        disposed = true;
        detachComposer();
        controller.close();
    }

    private static void showAction(TextView action, boolean visible) {
        action.setEnabled(visible);
        action.setVisibility(visible ? View.VISIBLE : View.GONE);
    }

    private TextView action(String title, Runnable click) {
        TextView action = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        action.setText(title);
        action.setTextSize(16);
        action.setTextColor(palette.link);
        action.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        action.setGravity(Gravity.CENTER);
        action.setPadding(dp(12), dp(12), dp(12), dp(12));
        action.setMinWidth(dp(48));
        action.setMinHeight(dp(48));
        action.setFocusable(true);
        action.setOnClickListener(view -> click.run());
        return action;
    }

    private TextView label(String text, int sp, int color, boolean bold) {
        TextView view = new TextView(context);
        view.setText(text);
        view.setTextColor(color);
        view.setTextSize(sp);
        view.setTypeface(Typeface.create("sans-serif", bold ? Typeface.BOLD : Typeface.NORMAL));
        return view;
    }

    private int dp(float value) { return Math.round(value * density); }
}
