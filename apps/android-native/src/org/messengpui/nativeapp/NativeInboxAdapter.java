package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.TextUtils;
import android.text.style.StyleSpan;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.text.DateFormat;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Date;
import java.util.HashMap;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.time.ZoneId;
import java.util.Locale;
import java.util.function.BiConsumer;
import java.util.function.Predicate;
import java.util.function.BooleanSupplier;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.function.Consumer;
import java.util.function.ToLongFunction;

import static org.messengpui.nativeapp.NativeInboxController.Screen;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Reply;
import org.messengpui.nativeapp.NativeInboxController.HistoryPosition;

/** Displays immutable inbox snapshots. List positions never stand in for opaque IDs. */
final class NativeInboxAdapter extends BaseAdapter {
    private static final long GROUP_GAP_MS = 5 * 60 * 1000;
    private static final long TIME_GAP_MS = 10 * 60 * 1000;
    /** A sender's picture beside their run of messages, and the room kept for it beside the others. */
    private static final int PICTURE_DP = 28, GUTTER_DP = 36;
    /** The box of a sticker. */
    static final int STICKER_DP = 120;
    /** What is left at the end of our own rows, as in Messenger. The state stands under the bubble. */
    private static final int OWN_END_DP = 8;
    /** A reader's picture under the last message of ours they read. */
    private static final int READER_DP = 14, FORWARD_DP = 44;
    /** Past the states a mark is drawn for: a read message carries pictures instead. */
    private static final int SEEN = StateMark.DELIVERED + 1;
    private final DateFormat time = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT);
    private final Context context;
    private final float density;
    private final Consumer<NativeInbox.Message> open;
    private final Consumer<Pending> remove;
    private final Consumer<NativeInbox.Message> actions;
    private final Consumer<Reply> openReply;
    private List<NativeInbox.Message> messages = Collections.emptyList();
    private List<Pending> pending = Collections.emptyList();
    private Screen screen;
    private String anchor;
    /** Who types in the open chat, shown as a bubble after its last row, or null. */
    private Typist typist;
    /** Our new messages whose saved rows are not shown yet, oldest first. */
    private List<NativeSendFlow.Waiting> waiting = Collections.emptyList();
    /** Those with a row of their own: of pictures sent together only the first, for all of them. */
    private List<NativeSendFlow.Waiting> alone = Collections.emptyList();
    /** The pictures that share the row of the first, and those that share the last received row. */
    private final Map<NativeSendFlow.Waiting, List<NativeSendFlow.Waiting>> going = new IdentityHashMap<>();
    private List<NativeSendFlow.Waiting> joining = Collections.emptyList();
    /** The mark each of our messages that has one carries, by ID, worked out once for the rows submitted. */
    private Map<String, Integer> marks = Collections.emptyMap();
    /** The message that shows when it was sent, by ID. */
    private String detail;
    private Consumer<Runnable> resizing = Runnable::run;
    private boolean quoted;
    /** What the open chat is called, or null. */
    String chatName;
    private Predicate<NativeInbox.Message> fromOwner;
    /** Whether a sender ID is the signed-in account, for a quoted original that is only an ID. */
    private Predicate<String> ownerId;
    private ChatDrafts drafts;
    private BooleanSupplier showDraft;
    /** Chats someone types in now. Their rows in the list say so in place of a preview. */
    private Set<String> typing = Collections.emptySet();
    private ToLongFunction<NativeInbox.Message> replyGeneration;
    private Consumer<NativeInbox.Message> reply;
    private final java.util.EnumMap<RowTime.Kind, DateFormat> rowTimes = new java.util.EnumMap<>(RowTime.Kind.class);
    private final java.util.EnumMap<RowTime.Kind, DateFormat> headingTimes = new java.util.EnumMap<>(RowTime.Kind.class);
    private static final int[] AVATAR_COLORS = {0xff195fa5, 0xff7251a3, 0xff08756a, 0xffa04160, 0xffa44f22};
    NativeInboxView.Features features;
    /** Set by the view before the first row is built. */
    Palette palette = Palette.LIGHT;
    int accent = Palette.LIGHT.outgoing;
    /** The open chat's theme, or null for the usual look; set through {@link #look}. */
    private ThemeLook look;
    /** Every bubble of one side shows the same sheet. */
    private final ThemedBubble.Shade ownShade = new ThemedBubble.Shade(), otherShade = new ThemedBubble.Shade();
    /** Whether something lies behind the rows, which then leave their ground clear. */
    boolean backdrop;

    void look(ThemeLook next) {
        look = next;
        if (next == null) return;
        int height = context.getResources().getDisplayMetrics().heightPixels;
        ownShade.set(next.own.colors, height);
        if (next.other != null) otherShade.set(next.other.colors, height);
    }

    /** Draws again the bubbles that moved since they were drawn, so their colors stay with the screen. */
    void follow(ViewGroup list) {
        for (int i = 0; i < list.getChildCount(); i++) {
            Object row = list.getChildAt(i).getTag();
            if (row instanceof HistoryRow) ((HistoryRow) row).bubble.follow();
            else if (row instanceof WaitingRow) ((WaitingRow) row).bubble.follow();
        }
    }

    /** What a row lays behind itself for this ground of its own. */
    private int cleared(int ground) { return backdrop && ground == palette.background ? 0 : ground; }

    /** The color of words straight on the chat's ground: over a theme's background, its own. */
    private int onGround(int usual) { return backdrop && look != null ? look.onGround(usual) : usual; }

    /** The quoted message behind a reply. */
    private void dressQuote(TextView quote) {
        ((GradientDrawable) quote.getBackground()).setColor(look == null ? palette.quote : look.quote);
        quote.setTextColor(look == null ? palette.muted : look.quoteInk);
    }

    /** The ring of how far a message got, seen on the chat's ground. */
    private void showMark(StateMark mark, int state) {
        int ink = backdrop && look != null ? look.groundInk : accent;
        mark.show(state, ink, backdrop && look != null ? ThemeLook.against(ink) : palette.background);
    }

    /** The place of the state under our bubble, at its end. */
    private LinearLayout.LayoutParams underneath() {
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(dp(StateMark.SIZE_DP), dp(StateMark.SIZE_DP));
        place.topMargin = dp(2);
        place.setMarginEnd(dp(4));
        return place;
    }

    /** Whether nothing newer is on its way. */
    private boolean last(NativeSendFlow.Waiting row) {
        for (int at = waiting.size() - 1; at >= 0; at--) {
            if (waiting.get(at) == row) return true;
            if (!waiting.get(at).unsent()) return false;
        }
        return false;
    }

    private int inkOnAccent() { return look == null ? palette.inkOn(accent) : look.accentInk; }
    private long generation;
    /** The message the reader was just taken to, lit at this strength from 1 down to 0. */
    private String highlighted;
    private String searchedFor;
    /** The words of the search on show, to mark in its results. */
    private SearchWords searched;
    /** The name of the signed-in account, or nothing while unknown. */
    String ownName = "";
    /** The match being fetched, by message ID, or null. */
    private String opening;
    private float glow;

    NativeInboxAdapter(Context context, float density, Consumer<NativeInbox.Message> open,
            Consumer<Pending> remove, Consumer<NativeInbox.Message> actions, Consumer<Reply> openReply) {
        this.context = context;
        this.density = density;
        this.open = open;
        this.remove = remove;
        this.actions = actions;
        this.openReply = openReply;
    }

    void submit(Screen screen, List<NativeInbox.Message> next, String anchor, List<Pending> unsent) {
        submit(screen, next, anchor, unsent, false);
    }

    void submit(Screen screen, List<NativeInbox.Message> next, String anchor, List<Pending> unsent, boolean quoted) {
        submit(screen, next, anchor, unsent, quoted, waiting);
    }

    /**
     * The received rows and the waiting ones change together, so a message is never shown twice or not
     * at all. True when the waiting rows changed.
     */
    boolean submit(Screen screen, List<NativeInbox.Message> next, String anchor, List<Pending> unsent, boolean quoted,
            List<NativeSendFlow.Waiting> rows) {
        boolean moved = !waiting.equals(rows);
        if (!moved && this.screen == screen && messages == next && pending == unsent && this.quoted == quoted
                && Objects.equals(this.anchor, anchor)) return false;
        waiting = rows;
        if (drafts != null && (this.screen == Screen.THREADS || screen == Screen.THREADS)) drafts.invalidatePreviews();
        this.quoted = quoted;
        // New rows keep a waiting tap; leaving the screen does not.
        if (this.screen != screen) taps.cancel();
        this.screen = screen;
        this.anchor = anchor;
        messages = next;
        pending = unsent;
        marks = marks();
        arrange();
        generation++;
        notifyDataSetChanged();
        return moved;
    }

    /**
     * The newest of our messages shows how far it got, until someone has read it. An older one shows it
     * only where it got less far than something newer, so no message looks further along than it is known to be.
     * Below the oldest message with a receipt nothing is known, which is not the same as "only sent": those
     * were often sent before this app kept receipts.
     */
    private Map<String, Integer> marks() {
        if (screen != Screen.HISTORY || fromOwner == null) return Collections.emptyMap();
        Map<String, Integer> found = new HashMap<>();
        // A row on its way below them has the only mark at once, so that none moves when it is confirmed.
        int newer = waiting.stream().anyMatch(row -> !row.unsent()) ? StateMark.SENT : 0;
        int known = messages.size();
        while (known > 0 && !messages.get(known - 1).delivered && !messages.get(known - 1).seen) known--;
        for (int i = 0; i < messages.size(); i++) { // Newest first.
            NativeInbox.Message message = messages.get(i);
            if (message.unsent || message.event() || !mine(message)) continue;
            if (newer != 0 && i >= known) break;
            int reached = message.seen ? SEEN : message.delivered ? StateMark.DELIVERED : StateMark.SENT;
            if (reached < SEEN && (newer == 0 || reached < newer)) found.put(message.id, reached);
            newer = Math.max(newer, reached);
        }
        return found;
    }

    // ---- pictures that share a row ------------------------------------------------------------------

    /** The rows of the chat on screen where pictures may share one, or null where each message has its own. */
    private List<PhotoRuns.Line> lines;
    /** The row of each message of {@link #lines}. */
    private Map<String, Integer> rowOf = Collections.emptyMap();
    /** Stable ID from the list tap, kept when the badge changes during this visit. */
    String firstUnread;
    private static final String UNREAD = "Unread messages";

    /** A photo or a video with nothing else to say: no words, no quote, one file. */
    private boolean pictured(NativeInbox.Message message) {
        return (message.kind == NativeInbox.KIND_IMAGE || message.kind == NativeInbox.KIND_VIDEO) && !message.unsent
                && (message.body == null || message.body.isEmpty()) && message.reply == null && message.card == null
                && message.activity.reaction == 0 && (features.mediaStamp(message) & 63) <= 1;
    }

    private void arrange() {
        if (screen != Screen.HISTORY || fromOwner == null || features == null || messages.isEmpty()) {
            lines = null;
            rowOf = Collections.emptyMap();
            gather();
            return;
        }
        lines = PhotoRuns.arrange(messages, this::pictured, firstUnread);
        rowOf = new HashMap<>();
        for (int row = 0; row < lines.size(); row++) for (String id : lines.get(row).ids) rowOf.put(id, row);
        gather();
    }

    /** Pictures on their way lie as they will once they are saved, beside those of them that already are. */
    private void gather() {
        going.clear();
        joining = Collections.emptyList();
        NativeInbox.Message newest = lines == null ? null : messages.get(0);
        String last = newest != null && mine(newest) && pictured(newest) ? newest.set : null;
        Map<String, List<NativeSendFlow.Waiting>> sets = new HashMap<>();
        alone = new ArrayList<>(waiting.size());
        for (NativeSendFlow.Waiting row : waiting) {
            if (lines == null || row.set == null || row.unsent() || !(row.picture instanceof Drawable)) {
                alone.add(row);
                continue;
            }
            List<NativeSendFlow.Waiting> set = sets.get(row.set);
            if (set == null) {
                sets.put(row.set, set = new ArrayList<>());
                if (row.set.equals(last)) joining = set;
                else {
                    alone.add(row);
                    going.put(row, set);
                }
            }
            set.add(row);
        }
        // One without the others is a picture like any.
        going.values().removeIf(set -> set.size() == 1);
    }

    /** Whether this received row is of several pictures, or will be. */
    private boolean set(int position) {
        return lines != null && (lines.get(position).set() || position == lines.size() - 1 && !joining.isEmpty());
    }

    /** How many rows the received messages take. */
    private int received() { return lines == null ? messages.size() : lines.size(); }

    /** Every message of a received row. */
    List<String> keys(int position) {
        if (lines == null || position < 0 || position >= lines.size()) {
            String key = key(position);
            return key == null ? Collections.emptyList() : Collections.singletonList(key);
        }
        return java.util.Arrays.asList(lines.get(position).ids);
    }

    private PhotoGridRow grid(View recycled) {
        return recycled != null && recycled.getTag() instanceof PhotoGridRow
                ? (PhotoGridRow) recycled.getTag() : new PhotoGridRow(context, density, gridHost);
    }

    /** Pictures of which none is saved yet, with the heading of a single one. */
    private View goingView(int position, View recycled) {
        PhotoGridRow row = grid(recycled);
        NativeSendFlow.Waiting first = alone.get(position - saved());
        NativeSendFlow.Waiting before = position > saved() ? alone.get(position - saved() - 1) : null;
        PhotoGridRow.Info info = new PhotoGridRow.Info();
        info.own = info.start = true;
        info.side = dp(16);
        info.end = dp(OWN_END_DP);
        info.said = "You";
        for (NativeSendFlow.Waiting one : going.get(first)) if (!one.words.isEmpty()) info.words = one.words;
        long above = before != null ? before.sentAtMs : messages.isEmpty() ? 0 : messages.get(0).timestampMs;
        info.date = first.sentAtMs - above >= TIME_GAP_MS ? headingTime(first.sentAtMs) : null;
        row.bind(Collections.emptyList(), going.get(first), info);
        return row.container;
    }

    private View gridView(int position, View recycled) {
        PhotoGridRow row = grid(recycled);
        PhotoRuns.Line line = lines.get(position);
        int index = receivedIndex(position);
        NativeInbox.Message first = messages.get(index);
        NativeInbox.Message previous = index + 1 < messages.size() ? messages.get(index + 1) : null;
        int newest = index - line.size() + 1;
        NativeInbox.Message next = newest > 0 ? messages.get(newest - 1) : null;
        List<NativeInbox.Message> set = new ArrayList<>();
        for (String id : line.ids) {
            for (int i = newest; i <= index; i++) if (messages.get(i).id.equals(id)) set.add(messages.get(i));
        }
        PhotoGridRow.Info info = new PhotoGridRow.Info();
        info.own = mine(first);
        info.start = startsRun(first, previous);
        boolean theirs = !info.own;
        info.side = theirs ? dp(16) + dp(GUTTER_DP) : dp(16);
        info.end = info.own ? dp(OWN_END_DP) : dp(16);
        info.date = previous == null || first.timestampMs - previous.timestampMs >= TIME_GAP_MS
                ? headingTime(first.timestampMs) : null;
        if (first.id.equals(firstUnread)) info.date = unreadLine(info.date);
        info.name = theirs && info.start && names(first) ? first.sender() : null;
        info.said = info.own ? "You" : first.sender();
        info.face = theirs && (next == null || next.event() || startsRun(next, messages.get(newest))) ? first : null;
        row.bind(set, position == lines.size() - 1 ? joining : Collections.emptyList(), info);
        return row.container;
    }

    private class GridHost implements PhotoGridRow.Host {
        @Override public NativeInboxView.Features features() { return features; }
        @Override public Palette palette() { return palette; }
        @Override public int accent() { return accent; }
        @Override public int ink() { return inkOnAccent(); }
        @Override public int ground() { return cleared(palette.background); }
        @Override public int words(int usual) { return onGround(usual); }
        @Override public long generation() { return generation; }
        @Override public void open(NativeInbox.Message message) { features.openMedia(message); }
        @Override public void openSet(List<NativeInbox.Message> set) { features.openSet(set); }
        @Override public void actions(NativeInbox.Message message) {
            taps.cancel();
            actions.accept(message);
        }
        @Override public long replyGeneration(NativeInbox.Message message) {
            return replyGeneration == null ? -1 : replyGeneration.applyAsLong(message);
        }
        @Override public void reply(NativeInbox.Message message) { reply.accept(message); }
        @Override public Integer mark(String id) { return marks.get(id); }
        @Override public Integer mark(NativeSendFlow.Waiting row) {
            return !last(row) ? null : row.confirmed() ? StateMark.SENT : StateMark.SENDING;
        }
        @Override public float lit(String id) { return id.equals(highlighted) ? glow : -1; }
        @Override public void face(TextView view, NativeInbox.Message message) {
            if (message == null) {
                features.avatar(view, null);
                return;
            }
            ((GradientDrawable) view.getBackground()).setColor(avatarColor(message.senderId));
            view.setText(initial(message.sender()));
            features.avatar(view, pictureKey(message.senderId, message.threadId));
        }
        @Override public void reader(TextView view, String id, String name, String thread) {
            readerFace(view, id, name, thread);
        }
    }

    private final PhotoGridRow.Host gridHost = new GridHost();

    /** For pictures inside a message's own row, which has the state, the reply swipe and the light itself. */
    private final class PieceHost extends GridHost {
        @Override public void actions(NativeInbox.Message piece) { super.actions(piece.whole); }
        @Override public long replyGeneration(NativeInbox.Message piece) { return -1; }
        @Override public Integer mark(String id) { return null; }
        @Override public float lit(String id) { return -1; }
    }

    /** The round picture of someone who read a message, over their initial; a null ID lets go of it. */
    private void readerFace(TextView view, String id, String name, String thread) {
        if (id != null) {
            GradientDrawable ground = new GradientDrawable();
            ground.setCornerRadius(dp(ReachSign.FACE_DP));
            ground.setColor(avatarColor(id));
            view.setBackground(ground);
            view.setText(initial(NativeInbox.Message.personName(name, id)));
        }
        if (features != null) features.avatar(view, id == null ? null : pictureKey(id, thread));
    }

    /** Told of a tap on a message that never left. */
    void onUnsent(Consumer<NativeSendFlow.Waiting> tapped) { unsent = tapped; }

    private Consumer<NativeSendFlow.Waiting> unsent = row -> { };

    /** Messenger’s words. */
    /** In Messenger's words. */
    static final String LATER = "Waiting for network";
    static final String UNSENT = "Send failed. Tap to retry or delete.",
            UNSURE = "Not confirmed. Tap to retry or delete.";

    /** Runs a change to the height of a row, so that the list can keep a reader at its end there. */
    void onResize(Consumer<Runnable> around) { resizing = around; }

    private final DoubleTap taps = new DoubleTap();
    /** Null unless a second tap on a message's text can react to it. */
    private Predicate<NativeInbox.Message> reactable;
    private Consumer<NativeInbox.Message> heart;

    void doubleTaps(Predicate<NativeInbox.Message> reactable, Consumer<NativeInbox.Message> heart) {
        this.reactable = reactable;
        this.heart = heart;
    }

    /** The one tap that may wait for a second: the one that only shows when the message was sent. */
    private void tapped(View on, NativeInbox.Message message) {
        boolean waits = reactable != null && reactable.test(message);
        taps.tap(on, message.id, () -> toggleDetail(message.id), waits ? () -> heart.accept(message) : null);
    }

    private void toggleDetail(String id) {
        resizing.accept(() -> {
            detail = id.equals(detail) ? null : id;
            notifyDataSetChanged();
        });
    }

    List<NativeSendFlow.Waiting> waiting() { return waiting; }

    /** Changes only the waiting rows. True when they changed. */
    boolean waiting(List<NativeSendFlow.Waiting> rows) {
        if (waiting.equals(rows)) return false;
        waiting = rows;
        marks = marks();
        gather();
        notifyDataSetChanged();
        return true;
    }

    /** Someone typing: their names as {@link NativeWebSession#typingNative} gives them. */
    static final class Typist {
        final String[] names;
        /** The first one's ID for their picture, or null when it is not known. */
        final String sender;
        final String thread;

        Typist(String thread, String[] names, String sender) {
            this.thread = thread;
            this.names = names;
            this.sender = sender;
        }

        String said() { return NativeWebInbox.typing(names); }

        @Override public boolean equals(Object other) {
            if (!(other instanceof Typist)) return false;
            Typist that = (Typist) other;
            return thread.equals(that.thread) && java.util.Arrays.equals(names, that.names)
                    && Objects.equals(sender, that.sender);
        }

        @Override public int hashCode() { return thread.hashCode() + java.util.Arrays.hashCode(names); }
    }

    /** Shows or removes the typing bubble. True when that changed the list. */
    boolean typist(Typist next) {
        if (Objects.equals(typist, next)) return false;
        typist = next;
        notifyDataSetChanged();
        return true;
    }

    /** Whether the last row is the typing bubble. */
    private boolean typingRow() {
        return typist != null && screen == Screen.HISTORY && !messages.isEmpty();
    }

    /** How many rows there are before those of messages on their way. */
    private int saved() { return received() + pending.size(); }

    List<Pending> pending() { return pending; }

    /** Lights the row of this message, or none. */
    /** Before the results of {@code query} are submitted. */
    void searching(String query) {
        if (query.equals(searchedFor)) return;
        searchedFor = query;
        searched = new SearchWords(query);
    }

    void highlight(String id) {
        highlighted = id;
        glow = 1;
        notifyDataSetChanged();
    }

    /** How strong the light is now. Rows on screen are repainted with {@link #paint}. */
    void glow(float level) { glow = level; }

    void paint(View row) {
        if (row != null && row.getTag() instanceof HistoryRow) ((HistoryRow) row.getTag()).paint();
        else if (row != null && row.getTag() instanceof PhotoGridRow) ((PhotoGridRow) row.getTag()).paint();
    }

    /** Thread rows are web-session metadata: saved name, encryption state and last activity. */
    void showWebThreads(Predicate<NativeInbox.Message> owns) { showWebThreads(owns, id -> false); }

    void showWebThreads(Predicate<NativeInbox.Message> owns, Predicate<String> ownsId) {
        fromOwner = owns;
        ownerId = ownsId;
    }

    void swipeReplies(ToLongFunction<NativeInbox.Message> generation, Consumer<NativeInbox.Message> reply) {
        this.replyGeneration = generation;
        this.reply = reply;
    }

    private BiConsumer<NativeInbox.Message, SwipeRow.Act> listAction;
    /** The rows are the Archived list, whose chats can be brought back instead of put away. */
    boolean archivedList;

    void listActions(BiConsumer<NativeInbox.Message, SwipeRow.Act> listAction) { this.listAction = listAction; }

    void showDrafts(ChatDrafts drafts, BooleanSupplier allowed) {
        this.drafts = drafts;
        this.showDraft = allowed;
    }

    /** Draws again only the rows on screen that started or stopped typing. */
    void typing(Set<String> now, ViewGroup list) {
        if (typing.equals(now)) return;
        typing = now;
        for (int i = 0; i < list.getChildCount(); i++) {
            Object row = list.getChildAt(i).getTag();
            if (row instanceof WebRow) ((WebRow) row).retype();
        }
    }

    /** Turns the dots of the rows on screen on and off, and leaves every row that did not change. */
    void presence(ViewGroup list) {
        for (int i = 0; i < list.getChildCount(); i++) {
            Object row = list.getChildAt(i).getTag();
            if (row instanceof WebRow) ((WebRow) row).presence();
        }
    }

    /** The chats of the list on screen, for the question about who is active. */
    List<String> shownChats(ViewGroup list) {
        List<String> found = new ArrayList<>(list.getChildCount());
        for (int i = 0; i < list.getChildCount(); i++) {
            Object row = list.getChildAt(i).getTag();
            if (row instanceof WebRow && ((WebRow) row).shown != null) found.add(((WebRow) row).shown.threadId);
        }
        return found;
    }

    boolean mine(NativeInbox.Message message) {
        return fromOwner != null && fromOwner.test(message);
    }

    // Keep thread heads and search results newest first. History is read from top
    // to bottom. Reverse only the address calculation, never the immutable pages.
    // A row that several messages share answers for its oldest; past the received rows the count goes negative.
    int receivedIndex(int position) {
        if (lines != null && position >= 0) {
            return position < lines.size() ? messages.size() - 1 - lines.get(position).from : lines.size() - 1 - position;
        }
        return screen == Screen.HISTORY ? messages.size() - 1 - position : position;
    }

    int receivedPosition(int index) {
        if (lines != null && index >= 0 && index < messages.size()) return rowOf.get(messages.get(index).id);
        return screen == Screen.HISTORY ? messages.size() - 1 - index : index;
    }

    /** What names a received row across reads. A thread row names its chat, not the message it previews. */
    String key(int position) {
        if (position < 0 || position >= received()) return null;
        NativeInbox.Message message = messages.get(receivedIndex(position));
        return screen == Screen.THREADS ? message.threadId : message.id;
    }

    /** What the reactions on the messages drawn lately were, so that a new one is seen to come. */
    private final Map<String, String> reactionsShown = new java.util.LinkedHashMap<String, String>() {
        @Override protected boolean removeEldestEntry(Map.Entry<String, String> eldest) { return size() > 200; }
    };

    /** Whether a message on the screen before has other reactions now, and some. */
    private boolean reacted(String id, String counts) {
        String now = counts == null ? "" : counts, before = reactionsShown.put(id, now);
        return before != null && !now.isEmpty() && !now.equals(before);
    }

    int find(String key) {
        if (key == null) return -1;
        for (int i = 0; i < messages.size(); i++) {
            NativeInbox.Message message = messages.get(i);
            if (key.equals(screen == Screen.THREADS ? message.threadId : message.id)) return receivedPosition(i);
        }
        return -1;
    }

    /** When the row was sent, or 0 past the received rows. */
    long time(int position) {
        return position < 0 || position >= received() ? 0 : messages.get(receivedIndex(position)).timestampMs;
    }

    HistoryPosition capture(int index, int top) {
        if (index < 0 || index >= getCount()) return null;
        // A message on its way is not a row to come back to: the newest saved one is.
        if (index >= saved()) return new HistoryPosition(null, 0, top);
        int received = receivedIndex(index);
        String id = received < 0 ? pending.get(-1 - received).clientId : null;
        return new HistoryPosition(id, Math.max(0, received), top);
    }

    int locate(HistoryPosition saved) {
        if (saved == null) return -1;
        if (saved.clientId == null) return receivedPosition(saved.receivedIndex);
        for (int i = 0; i < pending.size(); i++) {
            if (saved.clientId.equals(pending.get(i).clientId)) return received() + i;
        }
        return -1;
    }

    private int sent() { return saved() + (screen == Screen.HISTORY ? alone.size() : 0); }
    @Override public int getCount() { return sent() + (typingRow() ? 1 : 0); }
    @Override public Object getItem(int position) {
        if (position >= sent()) return typist;
        return position < received() ? messages.get(receivedIndex(position))
                : position < saved() ? pending.get(position - received()) : alone.get(position - saved());
    }
    /** Stands above the first message once that is known to be the first, or null. */
    private ChatStart start;

    /** True when the rows changed. */
    boolean start(ChatStart next) {
        if (start == next) return false;
        start = next;
        notifyDataSetChanged();
        return true;
    }

    private boolean starts(int position) {
        return position == 0 && start != null && screen == Screen.HISTORY && received() > 0;
    }

    @Override public int getViewTypeCount() { return 8; }
    @Override public int getItemViewType(int position) {
        return starts(position) ? 7 : rowType(position);
    }

    private int rowType(int position) {
        return position >= sent() ? 5 : position >= saved() ? going.containsKey(alone.get(position - saved())) ? 6 : 4 : position >= received() ? 1 : screen != Screen.HISTORY ? 0
                : set(position) ? 6
                : messages.get(receivedIndex(position)).event() ? 3 : 2;
    }
    @Override public long getItemId(int position) { return position; }

    @Override public View getView(int position, View recycled, ViewGroup parent) {
        if (!starts(position)) return rowView(position, recycled);
        // One row of the chat, so it is made anew. Whoever looks for the message finds it by the tag.
        LinearLayout both = new LinearLayout(context);
        both.setOrientation(LinearLayout.VERTICAL);
        both.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
        if (start.view.getParent() != null) ((ViewGroup) start.view.getParent()).removeView(start.view);
        both.addView(start.view, new LinearLayout.LayoutParams(-1, -2));
        View row = rowView(position, null);
        both.addView(row, new LinearLayout.LayoutParams(-1, -2));
        both.setTag(row.getTag());
        return both;
    }

    private View rowView(int position, View recycled) {
        if (position >= sent()) {
            TypingRow row = recycled != null && recycled.getTag() instanceof TypingRow
                    ? (TypingRow) recycled.getTag() : new TypingRow();
            row.bind(typist);
            return row.container;
        }
        if (position >= saved() && going.containsKey(alone.get(position - saved()))) return goingView(position, recycled);
        if (position >= saved()) {
            WaitingRow row = recycled != null && recycled.getTag() instanceof WaitingRow
                    ? (WaitingRow) recycled.getTag() : new WaitingRow();
            row.bind(position);
            return row.container;
        }
        if (position >= received()) {
            PendingRow row = recycled != null && recycled.getTag() instanceof PendingRow
                    ? (PendingRow) recycled.getTag() : new PendingRow();
            Pending item = (Pending) getItem(position);
            row.quote.setVisibility(item.reply == null ? View.GONE : View.VISIBLE);
            row.quote.setText(item.reply == null ? "" : "You replied to " + item.reply.sender + "\n" + item.reply.excerpt);
            row.body.setText(item.body);
            long bound = generation;
            row.quote.setOnClickListener(item.reply == null ? null : view -> {
                if (bound == generation) openReply.accept(item.reply);
            });
            row.quote.setFocusable(item.reply != null);
            row.quote.setClickable(item.reply != null);
            row.quote.setContentDescription(item.reply == null ? null : "Open original message. " + row.quote.getText());
            row.discard.setOnClickListener(view -> {
                if (bound == generation) remove.accept(item);
            });
            return row.container;
        }
        if (set(position)) return gridView(position, recycled);
        int index = receivedIndex(position);
        NativeInbox.Message message = messages.get(index);
        if (screen == Screen.HISTORY && message.event()) {
            EventRow row = recycled != null && recycled.getTag() instanceof EventRow
                    ? (EventRow) recycled.getTag() : new EventRow();
            row.bind(message, index + 1 >= messages.size() ? null : messages.get(index + 1));
            return row.container;
        }
        if (screen == Screen.HISTORY) {
            HistoryRow row = recycled != null && recycled.getTag() instanceof HistoryRow
                    ? (HistoryRow) recycled.getTag() : new HistoryRow();
            NativeInbox.Message previous = index + 1 >= messages.size() ? null : messages.get(index + 1);
            NativeInbox.Message next = index == 0 ? null : messages.get(index - 1);
            row.bind(message, previous, next, message.id.equals(anchor));
            return row.container;
        }
        if (fromOwner != null && screen == Screen.THREADS) {
            WebRow row = recycled != null && recycled.getTag() instanceof WebRow
                    ? (WebRow) recycled.getTag() : new WebRow();
            row.bind(message);
            return row.container;
        }
        Row row = recycled != null && recycled.getTag() instanceof Row
                ? (Row) recycled.getTag() : new Row();
        boolean result = screen == Screen.SEARCH;
        NativeInbox.Preview local = screen == Screen.THREADS ? message.preview : null;
        boolean showLocal = local != null && (local.draft || local.pendingCount > 0);
        String displayed = showLocal ? localText(local) : message.display();
        String identity = message.threadId;
        boolean elsewhere = message.serverMatch == NativeInbox.Message.MATCH_ELSEWHERE;
        if (result && message.serverMatch != NativeInbox.Message.SAVED_ROW) {
            if (message.senderName != null) identity += " · " + message.senderName;
            if (elsewhere) identity += " · " + time.format(new Date(message.timestampMs));
            if (message.id.equals(opening)) identity += " · Opening…";
        } else if (result && !message.threadId.equals(message.senderId)) identity += " · " + message.sender();
        if (result && fromOwner != null) identity = foundIn(message);
        boolean unread = !result && message.activity.read == NativeInbox.Activity.UNREAD;
        row.identity.setText(unread ? "●  " + identity : identity);
        row.identity.setTextColor(unread ? palette.linkStrong : palette.ink);
        row.body.setTypeface(unread ? row.bold : row.normal);
        row.body.setText(result ? marked(displayed) : displayed);
        row.body.setTextColor(!showLocal ? palette.secondary
                : local.draft ? palette.danger : palette.linkStrong);
        row.container.setContentDescription((message.serverMatch == NativeInbox.Message.MATCH_CHAT ? "Search in "
                : result ? fromOwner == null ? "Open matching message in " : "Open matching message from " : "Open local conversation ") + identity + (unread ? ". Unread. " : ". ") + displayed);
        // ListView can still dispatch a click from an old child before the next layout.
        long bound = generation;
        row.container.setOnClickListener(view -> {
            if (bound == generation) open.accept(message);
        });
        row.container.setOnLongClickListener(result ? null : view -> {
            if (bound != generation) return false;
            actions.accept(message);
            return true;
        });
        row.container.setLongClickable(!result);
        return row.container;
    }

    /** Marks the match that is being fetched before its chat opens, or none. */
    void opening(String id) {
        if (Objects.equals(opening, id)) return;
        opening = id;
        notifyDataSetChanged();
    }

    /** The part of a match that has the words, with the words in bold. */
    private CharSequence marked(String text) {
        if (searched == null) return text;
        String shown = searched.excerpt(text);
        int[] pairs = searched.in(shown);
        if (pairs.length == 0) return shown;
        SpannableString out = new SpannableString(shown);
        for (int i = 0; i < pairs.length; i += 2)
            out.setSpan(new StyleSpan(Typeface.BOLD), pairs[i], pairs[i + 1], Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        return out;
    }

    /** Names and a time over a signed-in match: the chat only in the search of all chats, and never an ID. */
    private String foundIn(NativeInbox.Message message) {
        String chat = message.chat == null || message.chat.equals(message.threadId) ? "" : message.chat.trim();
        // The server names who sent a match, and gives no ID.
        boolean own = mine(message) || message.senderId.isEmpty() && ownName.equals(message.senderName);
        String name = own ? "You" : message.senderName == null ? "" : message.senderName.trim();
        StringBuilder text = new StringBuilder(chat);
        for (String part : new String[] {name.equals(chat) ? "" : name, time.format(new Date(message.timestampMs)),
                message.id.equals(opening) ? "Opening…" : ""}) {
            if (!part.isEmpty()) text.append(text.length() == 0 ? "" : " · ").append(part);
        }
        return text.toString();
    }

    private static String localText(NativeInbox.Preview local) {
        String label = local.draft ? "Draft" : "Unsent";
        if (local.pendingCount > 1 || local.draft && local.pendingCount == 1) {
            label = (local.draft ? "Draft · " : "") + local.pendingCount + " unsent";
        }
        return NativeInboxController.hasQueryText(local.excerpt) ? label + " · " + local.excerpt : label;
    }

    /**
     * The parts of a history row that are its message, in drawing order, when {@code row} shows the message
     * {@code id}; else null. The time, the sender's name, the pictures, the mark and the state line are not
     * among them.
     */
    List<View> heldParts(View row, String id) {
        if (row.getTag() instanceof PhotoGridRow) {
            PhotoGridRow grid = (PhotoGridRow) row.getTag();
            return grid.container == row ? grid.parts(id) : null;
        }
        if (!(row.getTag() instanceof HistoryRow)) return null;
        HistoryRow held = (HistoryRow) row.getTag();
        NativeInbox.Message bound = held.container.bound;
        if (held.container != row || bound == null || !bound.id.equals(id)) return null;
        List<View> parts = new ArrayList<>();
        for (View part : held.parts()) {
            if (part != null && part.getVisibility() == View.VISIBLE) parts.add(part);
        }
        return parts;
    }

    /** The callback belongs to the current binding only. A failed worker
     * must check the view tag before invoking it. */
    static class PreviewImage extends ImageView {
        private Runnable fallback;
        PreviewImage(Context context) { super(context); }
        final void otherwise(Runnable show) { fallback = show; }
        void unavailable() {
            Runnable show = fallback;
            fallback = null;
            if (show != null) show.run();
        }
    }

    private final class HistoryRow {
        final ReplyRow container = new ReplyRow();
        /** Let Android handle vertical scrolling, click, text selection and long
         * press until a short, distinctly horizontal drag claims this bubble. */
        private final class ReplyRow extends LinearLayout {
            private NativeInbox.Message bound, target;
            private long page, opened;
            private float startX, startY;
            private final ReplySwipe swipe = new ReplySwipe(this, density, this::slide);

            ReplyRow() { super(NativeInboxAdapter.this.context); }

            void bindTo(NativeInbox.Message message) {
                if (bound != message || page != generation) {
                    swipe.reset();
                    target = null;
                }
                bound = message;
                page = generation;
            }

            @Override public boolean dispatchTouchEvent(MotionEvent event) {
                int action = event.getActionMasked();
                if (action == MotionEvent.ACTION_DOWN) {
                    swipe.reset();
                    target = null;
                    startX = event.getX();
                    startY = event.getY();
                    // Only on the message: the ground beside it is the chat's own. The bar of a voice message is
                    // dragged for its own sake.
                    if (replyGeneration != null && page == generation && bound != null && !body.hasSelection()
                            && onMessage(startX, startY)
                            && !(voice != null && voice.getVisibility() == View.VISIBLE
                                    && voice.onBar(startX - voice.getLeft(), startY - voice.getTop()))) {
                        opened = replyGeneration.applyAsLong(bound);
                        if (opened >= 0) {
                            target = bound;
                            swipe.arm(event, mine(bound));
                        }
                    }
                    return super.dispatchTouchEvent(event);
                }
                NativeInbox.Message message = target;
                ReplySwipe.Turn turn = swipe.turn(event, page == generation && !body.hasSelection());
                switch (turn) {
                    case CLAIM: cancelParts(event); return true;
                    case REPLY:
                        if (message != null && replyGeneration.applyAsLong(message) == opened) reply.accept(message);
                        return true;
                    case DRAG: case END: return true;
                    default: break;
                }
                // A flick so quick that no movement was reported before it ended is not a tap: two of them would
                // send a heart.
                float up = Math.abs(event.getY() - startY);
                if (action == MotionEvent.ACTION_UP && up > dp(16)
                        && up > Math.abs(event.getX() - startX) && !body.hasSelection()) return cancelParts(event);
                return super.dispatchTouchEvent(event);
            }

            /** Whether this is on a part of the message, or so near beside it that a short one is still easy to catch. */
            private boolean onMessage(float x, float y) {
                for (View part : parts()) {
                    if (part != null && part.getVisibility() == View.VISIBLE && x >= part.getLeft() - dp(8)
                            && x < part.getRight() + dp(8) && y >= part.getTop() && y < part.getBottom()) return true;
                }
                return false;
            }

            private boolean cancelParts(MotionEvent event) {
                MotionEvent cancel = MotionEvent.obtain(event);
                cancel.setAction(MotionEvent.ACTION_CANCEL);
                try { return super.dispatchTouchEvent(cancel); } finally { cancel.recycle(); }
            }

            /** The whole message moves: what it quotes and the reactions on it stay with the bubble. */
            private void slide(float offset) {
                quote.setTranslationX(offset);
                if (quoted != null) quoted.setTranslationX(offset);
                body.setTranslationX(offset);
                preview.setTranslationX(offset);
                if (together != null) together.container.setTranslationX(offset);
                slid = offset;
                placeForward();
                reactions.setTranslationX(offset);
                if (card != null) card.setTranslationX(offset);
                if (readable != null) readable.setTranslationX(offset);
                if (voice != null) voice.setTranslationX(offset);
                for (int i = 0; i < getChildCount(); i++) {
                    View child = getChildAt(i);
                    if (child.getTag() == ChatMotion.OVERLAY) child.setTranslationX(offset);
                }
            }
        }
        private float downX, downY;
        final TextView date = new TextView(context);
        final TextView identity = new TextView(context);
        /** The message being answered, muted, under the reply that overlaps it. */
        final TextView quote = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() {
                return isClickable() ? "android.widget.Button" : super.getAccessibilityClassName();
            }
        };
        /** In place of the quote where the original is a picture. */
        private QuotedPicture quoted;
        /** The sender's picture, or their initial on a color. Decorative: the name is read with the message. */
        final TextView avatar = new TextView(context);
        final GradientDrawable circle = new GradientDrawable();
        final GradientDrawable pill = new GradientDrawable();
        final Typeface plain = Typeface.create("sans-serif", Typeface.NORMAL);
        final Typeface italic = Typeface.create("sans-serif", Typeface.ITALIC);
        final TextView body = new TextView(context) {
            @Override public boolean onTouchEvent(MotionEvent event) {
                if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                    downX = event.getX();
                    downY = event.getY();
                }
                if (fromOwner != null) return super.onTouchEvent(event);
                // Selectable text normally consumes the first click to acquire touch focus.
                // Take focus on release so scrolling and selection still belong to Android.
                if (event.getActionMasked() == MotionEvent.ACTION_UP && !hasFocus() && !hasSelection()) {
                    requestFocus();
                }
                return super.onTouchEvent(event);
            }
        };
        final ThemedBubble bubble = new ThemedBubble();
        /** The body's own link color, kept while a theme has it. */
        private ColorStateList links;
        /** Inline picture of an attachment. Hidden for text and for kinds without a preview. */
        final PreviewImage preview = new PreviewImage(context);
        /** In place of the picture where the message holds several. Made when a row first shows some. */
        private PhotoGridRow together;
        /** The round key beside a picture or card, and what it stands beside. Made when a row first shows one. */
        private TextView forward;
        private View beside;
        private final View.OnLayoutChangeListener moved =
                (view, l, t, r, b, wasL, wasT, wasR, wasB) -> { if (view == beside || view == forward) placeForward(); };
        private float slid;
        private boolean ours;
        final TextView edited = new TextView(context);
        final TextView reactions = new TextView(context);
        /** The state line a tap shows. */
        final TextView seen = new TextView(context);
        final StateMark mark = new StateMark(context);
        /** Who read up to here, under the bubble. Built only for the first reader this row shows. */
        private LinearLayout readers;
        private TextView more;
        private final List<TextView> faces = new ArrayList<>();
        final TextView reaction = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        /** Under the text. Built only for the first card this row shows. */
        LinkCardView card;
        ReadableCard readable;
        /** In place of the text of a voice message. Built only for the first one this row shows. */
        VoiceBubble voice;
        /** Whether this row is the found message of the local inbox, and whether its bubble is ringed. */
        private boolean matched, ringed;

        /** What is the message in this row, in drawing order. Some are null or hidden. */
        private View[] parts() {
            return new View[] {quote, quoted, preview, together == null ? null : together.container, voice, body, card,
                    readable, reactions};
        }

        /** The row's ground, and the ring that stands a reply off what it quotes. */
        void paint() {
            NativeInbox.Message message = container.bound;
            int ground = matched ? palette.selection
                    : message != null && message.id.equals(highlighted)
                    ? palette.between(palette.background, palette.selection, glow) : palette.background;
            container.setBackgroundColor(cleared(ground));
            // An unsent message keeps its outline.
            if (message != null && !message.unsent) {
                bubble.setStroke(ringed ? dp(2) : 0, ground);
                if (voice != null) voice.ring(ringed ? dp(2) : 0, ground);
            }
        }

        HistoryRow() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setOrientation(LinearLayout.VERTICAL);
            date.setGravity(Gravity.CENTER);
            date.setTextColor(palette.subtle);
            date.setTextSize(12);
            date.setPadding(0, dp(8), 0, dp(8));
            container.addView(date, new LinearLayout.LayoutParams(-1, -2));
            identity.setTextSize(12);
            identity.setPadding(dp(12), dp(4), dp(12), dp(4));
            identity.setMaxLines(2);
            identity.setEllipsize(TextUtils.TruncateAt.END);
            // As wide as its words: they can be tapped, and the ground beside them is the chat's.
            container.addView(identity, new LinearLayout.LayoutParams(-2, -2));
            container.setClipToPadding(false);
            GradientDrawable paper = new GradientDrawable();
            paper.setColor(palette.quote);
            paper.setCornerRadius(dp(18));
            quote.setBackground(paper);
            quote.setTextSize(14);
            quote.setTextColor(palette.muted);
            quote.setMaxWidth(dp(300));
            quote.setMaxLines(3);
            quote.setEllipsize(TextUtils.TruncateAt.END);
            quote.setPadding(dp(12), dp(8), dp(12), dp(16));
            quote.setVisibility(View.GONE);
            LinearLayout.LayoutParams behind = new LinearLayout.LayoutParams(-2, -2);
            behind.bottomMargin = -dp(8);
            container.addView(quote, behind);
            preview.setVisibility(View.GONE);
            container.addView(preview, new LinearLayout.LayoutParams(-2, -2));
            bubble.setCornerRadius(dp(18));
            body.setBackground(bubble);
            body.setPadding(dp(12), dp(8), dp(12), dp(8));
            body.setTextSize(16);
            body.setTextColor(palette.ink);
            // The signed-in chat opens its actions on a long press, and they hold Copy.
            body.setTextIsSelectable(fromOwner == null);
            body.setMaxWidth(dp(304));
            container.addView(body, new LinearLayout.LayoutParams(-2, -2));
            circle.setCornerRadius(dp(PICTURE_DP / 2));
            avatar.setGravity(Gravity.CENTER);
            // A fixed size: the letter stands for a picture, so large text must not clip it.
            avatar.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 13);
            avatar.setTextColor(Color.WHITE);
            avatar.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
            avatar.setIncludeFontPadding(false);
            avatar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            avatar.setVisibility(View.GONE);
            // Takes no height of its own: it sits in the start padding, level with the bubble's lower edge.
            LinearLayout.LayoutParams gutter = new LinearLayout.LayoutParams(dp(PICTURE_DP), dp(PICTURE_DP));
            gutter.topMargin = -dp(PICTURE_DP);
            gutter.setMarginStart(-dp(GUTTER_DP));
            mark.setVisibility(View.GONE);
            container.addView(avatar, gutter);
            // A small pill over the bubble's lower edge. The insets leave more to tap than is drawn.
            pill.setCornerRadius(dp(12));
            reactions.setBackground(new InsetDrawable(pill, 0, dp(2), 0, dp(10)));
            reactions.setTextSize(14);
            reactions.setTextColor(palette.ink);
            reactions.setPadding(dp(8), dp(4), dp(8), dp(12));
            LinearLayout.LayoutParams over = new LinearLayout.LayoutParams(-2, -2);
            over.topMargin = -dp(8);
            over.setMarginStart(dp(8));
            over.setMarginEnd(dp(8));
            container.addView(reactions, over);
            reaction.setTextSize(16);
            reaction.setTextColor(palette.linkStrong);
            reaction.setPadding(dp(12), dp(8), dp(12), dp(8));
            reaction.setFocusable(true);
            container.addView(reaction, new LinearLayout.LayoutParams(-2, -2));
            edited.setTextSize(12);
            edited.setTextColor(palette.subtle);
            edited.setPadding(dp(12), dp(2), dp(12), 0);
            container.addView(edited, new LinearLayout.LayoutParams(-2, -2));
            seen.setTextSize(12);
            seen.setTextColor(palette.muted);
            seen.setPadding(dp(12), dp(2), dp(12), 0);
            container.addView(mark, underneath());
            container.addView(seen, new LinearLayout.LayoutParams(-2, -2));
            container.setTag(this);
        }

        /** A recycled row lets go of every picture it no longer shows. */
        private void bindReaders(NativeInbox.Message message, boolean own) {
            String[] who = !message.unsent ? message.readers : null;
            int count = who == null ? 0 : who.length / 2;
            if (readers == null) {
                if (count == 0) return;
                readers = new LinearLayout(context);
                readers.setGravity(Gravity.CENTER_VERTICAL);
                more = new TextView(context);
                // "+4" also on a right-to-left screen.
                more.setTextDirection(View.TEXT_DIRECTION_LTR);
                more.setTextSize(11);
                more.setTextColor(palette.muted);
                more.setPaddingRelative(dp(4), 0, 0, 0);
                more.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                readers.addView(more, new LinearLayout.LayoutParams(-2, -2));
                LinearLayout.LayoutParams under = new LinearLayout.LayoutParams(-2, -2);
                under.topMargin = dp(2);
                // At the end of the row under anyone's message, as in Messenger.
                under.gravity = Gravity.END;
                container.addView(readers, container.indexOfChild(seen), under);
            }
            readers.setVisibility(count == 0 ? View.GONE : View.VISIBLE);
            // The rows of others end further in, and a picture must not step aside on its way down.
            LinearLayout.LayoutParams end = (LinearLayout.LayoutParams) readers.getLayoutParams();
            int margin = dp(own ? 4 : 4 + OWN_END_DP - 16);
            if (end.getMarginEnd() != margin) {
                end.setMarginEnd(margin);
                readers.setLayoutParams(end);
            }
            while (faces.size() < count) {
                TextView face = new TextView(context);
                face.setGravity(Gravity.CENTER);
                face.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 8);
                face.setTextColor(Color.WHITE);
                face.setIncludeFontPadding(false);
                face.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                GradientDrawable ground = new GradientDrawable();
                ground.setCornerRadius(dp(READER_DP / 2));
                face.setTag(ground);
                LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(dp(READER_DP), dp(READER_DP));
                place.setMarginStart(dp(2));
                // Before the count, which stays last.
                readers.addView(face, faces.size(), place);
                faces.add(face);
            }
            for (int i = 0; i < faces.size(); i++) {
                TextView face = faces.get(i);
                if (i >= count) {
                    if (face.getVisibility() == View.GONE) continue;
                    face.setVisibility(View.GONE);
                    if (features != null) features.avatar(face, null);
                    continue;
                }
                String id = who[2 * i];
                GradientDrawable ground = (GradientDrawable) face.getTag();
                ground.setColor(avatarColor(id));
                face.setBackground(ground);
                face.setText(initial(NativeInbox.Message.personName(who[2 * i + 1], id)));
                face.setVisibility(View.VISIBLE);
                if (features != null) features.avatar(face, pictureKey(id, message.threadId));
            }
            boolean counted = count > 0 && message.moreReaders > 0;
            more.setTextColor(onGround(palette.muted));
            more.setVisibility(counted ? View.VISIBLE : View.GONE);
            more.setText(counted ? "+" + message.moreReaders : "");
        }

        void bind(NativeInbox.Message message, NativeInbox.Message previous, NativeInbox.Message next, boolean anchored) {
            container.bindTo(message);
            // Only the local inbox marks the message a window was opened on; the signed-in chat lights it.
            boolean selected = anchored && fromOwner == null;
            long gap = previous == null ? Long.MAX_VALUE : message.timestampMs - previous.timestampMs;
            boolean detailed = message.id.equals(detail);
            boolean stamp = detailed || gap >= TIME_GAP_MS;
            boolean start = selected || startsRun(message, previous);
            boolean boundary = message.id.equals(firstUnread);
            String when = stamp ? headingTime(message.timestampMs) : null;
            date.setVisibility(stamp || boundary ? View.VISIBLE : View.GONE);
            date.setText(boundary ? unreadLine(when) : stamp ? when : "");
            date.setTextColor(onGround(boundary ? palette.linkStrong : palette.subtle));
            boolean own = mine(message);
            boolean showName = selected || !own && start && names(message);
            String author = own ? "You" : message.sender();
            container.setGravity(own ? Gravity.END : Gravity.START);
            identity.setTextAlignment(own ? View.TEXT_ALIGNMENT_VIEW_END : View.TEXT_ALIGNMENT_VIEW_START);
            Reply reference = message.reply;
            String answered = reference == null ? null : replyLine(message, reference, own, author);
            // The line that says who answered whom already names the sender.
            String found = selected ? (NativeInboxAdapter.this.quoted ? "Original · " : "Match · ") + author : "";
            String sent = message.forwarded && !message.unsent ? forwardLine(message, author) : null;
            String heading = answered != null ? (found.isEmpty() ? "" : found + "\n") + (message.kind == NativeInbox.KIND_BUMPED ? "" : "↪ ") + answered
                    : sent != null ? (found.isEmpty() ? "" : found + "\n") + sent
                    : selected ? found : showName ? author : "";
            identity.setVisibility(heading.isEmpty() ? View.GONE : View.VISIBLE);
            identity.setText(heading);
            identity.setTextColor(onGround(selected ? palette.linkStrong : palette.muted));
            edited.setTextColor(onGround(palette.subtle));
            seen.setTextColor(onGround(palette.muted));
            dressQuote(quote);
            boolean brought = reference != null && message.kind == NativeInbox.KIND_BUMPED && fromOwner != null;
            bindQuote(message, reference, brought, (found.isEmpty() ? "" : found + ". ") + answered);
            // Received messages of the signed-in chat keep room for the sender's picture.
            boolean theirs = fromOwner != null && !own;
            int side = theirs ? dp(16) + dp(GUTTER_DP) : dp(16);
            int end = own ? dp(OWN_END_DP) : dp(16);
            container.setPaddingRelative(side, dp(start ? 6 : 0), end, dp(2));
            // The time stays in the middle of the screen.
            date.setPaddingRelative(Math.max(0, end - side), dp(8), Math.max(0, side - end), dp(8));
            bindPicture(message, theirs && (next == null || next.event() || startsRun(next, message)));
            // A bump is the message it brings up, once more, as in Messenger. One that is not among the rows here
            // is told by its words.
            NativeInbox.Message original = brought ? among(reference.id) : null;
            NativeInbox.Message said = original == null || original.unsent ? message : original;
            if (brought) quote.setVisibility(View.GONE);
            boolean blue = own && !said.unsent && !selected;
            boolean attachment = features != null && !said.unsent && said.kind != NativeInbox.KIND_TEXT
                    && !NativeInbox.Message.unshown(said.kind);
            long mediaStamp = attachment ? features.mediaStamp(said) : 0;
            int count = (int)(mediaStamp & 63);
            // A non-media rebind must also unregister the old media key.
            preview.fallback = null;
            boolean tiled = bindTogether(said, count, own);
            if (tiled) features.drop(preview);
            boolean previewed = !tiled && features != null && features.preview(preview, said, dp(260), mediaStamp) && attachment;
            if (!previewed) { preview.setTag(null); preview.setVisibility(View.GONE); }
            // A file is a card with its name. An encrypted one keeps that name as its text; a plain one keeps a
            // caption there.
            boolean filed = attachment && said.kind == NativeInbox.KIND_DOCUMENT && count <= 1
                    && features.namesFiles();
            boolean named = filed && said.body != null && !said.id.startsWith("mid.");
            String caption = named || said.body == null ? "" : said.body;
            // Keep the file count visible even when the first photo replaces its label.
            // One sound plays in its own bubble. Several attachments are still chosen from a list.
            boolean voiced = attachment && count <= 1 && features.playsVoice()
                    && (said.kind == NativeInbox.KIND_VOICE || said.kind == NativeInbox.KIND_AUDIO);
            boolean available = attachment && !voiced && (said.kind != NativeInbox.KIND_OTHER || count > 0);
            // Data saving may have left the picture for a tap.
            boolean waits = previewed && features.waitsForTap(preview);
            String action = count > 1 ? count + " attachments · Tap to choose"
                    : available ? "Tap to open" : "Preview unavailable";
            boolean located = said.kind == NativeInbox.KIND_LOCATION || said.kind == NativeInbox.KIND_LIVE_LOCATION;
            ReadableContent.Place shared = located && !said.unsent ? ReadableContent.Place.parse(said.place) : null;
            ReadableContent.Poll asked = said.kind == NativeInbox.KIND_POLL && !said.unsent
                    ? ReadableContent.Poll.parse(said.pollText) : null;
            ReadableContent.Contact person = said.kind == NativeInbox.KIND_CONTACT && !said.unsent
                    ? ReadableContent.Contact.parse(said.contact) : null;
            // A card says what came; the bubble then holds only words the sender typed with it.
            boolean carded = shared != null || asked != null || person != null || filed;
            String shown = previewed || tiled || voiced || carded ? caption
                    : said.unsent ? said.unsentNotice(own)
                    : brought && said == message ? excerpt(reference) : said.display();
            if (attachment && !voiced && !filed && !tiled && (!previewed || count > 1)) shown += (shown.isEmpty() ? "" : "\n") + action;
            // A card stands in for text that is not there: no bubble with its label above it.
            boolean onlyCard = (said.card != null && !said.unsent && !attachment || carded) && caption.isEmpty();
            body.setVisibility((previewed || tiled || voiced) && shown.isEmpty() || onlyCard ? View.GONE : View.VISIBLE);
            // One to three emoji and nothing else: large, with no bubble. An implementation choice.
            boolean big = said.kind == NativeInbox.KIND_TEXT && !said.unsent && EmojiText.isBig(said.display());
            // An unsent message is an outline. A reply is ringed in the row's color, to stand off what it quotes.
            bubble.setColor(big ? 0 : blue ? accent : selected ? palette.selectionBubble
                    : said.unsent ? 0 : palette.incoming);
            // Only a theme has fills of its own, and only for a bubble that would have had a usual one.
            ThemeLook.Fill fill = look == null || big || said.unsent || selected ? null
                    : blue ? look.own : own ? null : look.other;
            bubble.shade(fill == null ? null : blue ? ownShade : otherShade);
            if (fill != null) {
                if (links == null) links = body.getLinkTextColors();
                body.setLinkTextColor(fill.ink);
            } else if (links != null) {
                body.setLinkTextColor(links);
                links = null;
            }
            matched = selected;
            // The ring is of the ground's color, which a background with a picture does not have.
            ringed = reference != null && !brought && !big && !backdrop;
            if (said.unsent) bubble.setStroke(dp(1), onGround(palette.divider));
            paint();
            body.setTypeface(said.unsent ? italic : plain);
            body.setTextSize(big ? 16 * EmojiText.bigScale(said.hotEmoji) : 16);
            CharSequence text = features == null || said.unsent ? shown : features.links(shown);
            if (said.mentions != null && !said.unsent && shown.startsWith(caption)) {
                text = MentionStyle.marked(text, caption.length(), said.mentions, said.mentioned);
            }
            body.setText(said.unsent ? text : DrawnFace.marked(text));
            if (features != null && !said.unsent) features.addresses(body);
            // An unsent message is a notice, not text: quieter than the rest.
            body.setTextColor(fill != null ? fill.ink
                    : blue ? inkOnAccent() : said.unsent ? onGround(palette.muted) : big ? onGround(palette.ink) : palette.ink);
            // How far our message got, in words: the line a tap shows, and the last thing TalkBack says.
            String reached = !own || said.unsent ? null
                    : NativeE2eeText.reached(message.seenBy, message.seen, message.delivered);
            String told = reached == null ? "" : ". " + reached;
            body.setContentDescription(showName ? null : author + ". " + shown + told);
            bindVoice(said, voiced, blue, selected, showName ? "" : author + ". ", told);
            String pictured = previewed ? (showName ? "" : author + ". ") + kindLabel(said.wordKind())
                    + (caption.isEmpty() ? "" : ". " + caption) + ". " : "";
            preview.setContentDescription(previewed ? pictured + (waits ? "Tap to load" : action) + told : null);
            if (previewed) {
                long binding = generation;
                preview.fallback = () -> {
                    if (binding != generation) return;
                    preview.setVisibility(View.GONE);
                    if (forward != null) forward.setVisibility(View.GONE);
                    preview.setContentDescription(null);
                    preview.setOnClickListener(null);
                    preview.setOnLongClickListener(null);
                    String fallback = said.display() + "\n" + action;
                    body.setVisibility(View.VISIBLE);
                    body.setText(fallback);
                    body.setContentDescription(showName ? null : author + ". " + fallback + told);
                };
            }
            boolean wasEdited = message.edited && !message.unsent;
            boolean pinned = message.pinned && !message.unsent;
            edited.setText(wasEdited && pinned ? "Edited · Pinned" : pinned ? "Pinned" : "Edited");
            edited.setVisibility(wasEdited || pinned ? View.VISIBLE : View.GONE);
            bindHistory(message, wasEdited);
            // The store already omits them for an unsent message; do not rely on it here.
            String counts = message.unsent ? null : message.reactions;
            reactions.setVisibility(counts == null ? View.GONE : View.VISIBLE);
            reactions.setText(counts == null ? "" : counts);
            if (reacted(message.id, counts) && features != null) features.pop(reactions);
            boolean inspect = counts != null && features != null;
            String viewer = message.myReaction == null ? "" : ". You reacted " + message.myReaction;
            reactions.setContentDescription(counts == null ? null : "Reactions: " + counts + viewer
                    + (inspect ? ". Show who reacted" : ""));
            boolean chose = inspect && message.myReaction != null;
            pill.setColor(chose ? palette.chip : palette.background);
            pill.setStroke(dp(1), chose ? palette.linkStrong : palette.divider);
            long reactionBinding = generation;
            reactions.setOnClickListener(!inspect ? null : v -> {
                if (reactionBinding == generation && features != null) features.showReactions(message);
            });
            reactions.setOnLongClickListener(!inspect ? null : v -> {
                if (reactionBinding != generation) return false;
                actions.accept(message);
                return true;
            });
            reactions.setClickable(inspect);
            reactions.setLongClickable(inspect);
            reactions.setFocusable(inspect);
            Integer state = marks.get(message.id);
            mark.setVisibility(state == null ? View.GONE : View.VISIBLE);
            if (state != null) showMark(mark, state);
            bindReaders(message, own);
            seen.setVisibility(detailed && reached != null ? View.VISIBLE : View.GONE);
            seen.setText(detailed && reached != null ? reached : "");
            int emoji = message.activity.reaction;
            reaction.setVisibility(emoji == 0 ? View.GONE : View.VISIBLE);
            reaction.setText(NativeInboxActivity.symbol(emoji));
            reaction.setContentDescription(emoji == 0 ? null : "Your local reaction, "
                    + NativeInboxActivity.label(emoji) + ". Change reaction");
            long bound = generation;
            // The local inbox keeps Android's own long press for text selection, and a tap opens reactions.
            // In the signed-in chat a tap opens a link or shows when the message was sent.
            body.setOnClickListener(view -> {
                if (bound != generation || body.hasSelection()) return;
                if (features != null && features.openLink(body, downX, downY)) return;
                if (available) features.openMedia(said);
                else if (brought && said == message) openReply.accept(reference);
                else if (features != null && !own && !message.unsent
                        && NativeInbox.Message.opensOnce(message.kind)) features.openOnce(message);
                else if (fromOwner == null) actions.accept(message);
                else tapped(body, message);
            });
            body.setOnLongClickListener(!attachment && fromOwner == null ? null : view -> {
                if (bound != generation || body.hasSelection()) return false;
                taps.cancel();
                actions.accept(message);
                return true;
            });
            preview.setOnClickListener(!previewed ? null : view -> {
                if (bound != generation) return;
                if (!features.waitsForTap(preview)) {
                    features.openMedia(said);
                    return;
                }
                features.loadNow(said);
                features.preview(preview, said, dp(260), mediaStamp);
                preview.setContentDescription(pictured + action + told);
            });
            preview.setOnLongClickListener(!previewed ? null : view -> {
                if (bound != generation) return false;
                actions.accept(message);
                return true;
            });
            reaction.setOnClickListener(emoji == 0 ? null : view -> {
                if (bound == generation) actions.accept(message);
            });
            reaction.setClickable(emoji != 0);
            bindCard(said, own, selected, showName ? "" : author + ". ", told);
            bindReadable(said, shared, asked, person, filed ? named ? said.body.trim() : "" : null, available, selected,
                    showName ? "" : author + ". ", told);
            // Messenger puts none beside a bump.
            bindForward(said, own, brought ? null : previewed ? preview : tiled ? together.container : filed ? readable
                    : said.card != null && !said.unsent ? card : null);
        }

        /** The photos and videos of a message that holds several, laid out like those sent one by one. */
        private boolean bindTogether(NativeInbox.Message message, int count, boolean own) {
            List<NativeInbox.Message> pieces = count > 1 ? features.pieces(message) : Collections.emptyList();
            if (together == null) {
                if (pieces.isEmpty()) return false;
                together = new PhotoGridRow(context, density, new PieceHost());
                container.addView(together.container, container.indexOfChild(preview) + 1, new LinearLayout.LayoutParams(-2, -2));
                // It is found by its row, not as one.
                together.container.setTag(null);
            }
            together.container.setVisibility(pieces.isEmpty() ? View.GONE : View.VISIBLE);
            PhotoGridRow.Info info = new PhotoGridRow.Info();
            info.own = own;
            info.said = own ? "You" : message.sender();
            together.bind(pieces, Collections.emptyList(), info);
            return !pieces.isEmpty();
        }

        /** Beside a picture, a file or a link's card, on the side where its row has room, as in Messenger. */
        private void bindForward(NativeInbox.Message message, boolean own, View at) {
            boolean shown = at != null && features != null && features.canForward(message);
            if (forward == null) {
                if (!shown) return;
                forward = new TextView(context) {
                    @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
                };
                GradientDrawable ground = new GradientDrawable();
                ground.setColor(palette.surface);
                ground.setCornerRadius(dp(FORWARD_DP / 2));
                forward.setBackground(new InsetDrawable(ground, dp(4), dp(4), dp(4), dp(4)));
                forward.setForeground(new InsetDrawable(
                        new MessageActionIcon(MessageActions.Action.FORWARD, palette.ink, dp(20)), dp(12), dp(12), dp(12), dp(12)));
                forward.setContentDescription(MessageActions.Action.FORWARD.label);
                forward.setFocusable(true);
                // Takes no height of its own.
                LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(dp(FORWARD_DP), dp(FORWARD_DP));
                place.topMargin = -dp(FORWARD_DP);
                container.addView(forward, place);
                forward.addOnLayoutChangeListener(moved);
            }
            ours = own;
            if (shown && at != beside) {
                if (beside != null) beside.removeOnLayoutChangeListener(moved);
                at.addOnLayoutChangeListener(moved);
                beside = at;
            }
            forward.setVisibility(shown ? View.VISIBLE : View.GONE);
            long bound = generation;
            forward.setOnClickListener(!shown ? null : view -> { if (bound == generation) features.forward(message); });
            placeForward();
        }

        /** Level with the middle of what it stands beside, just past its inner edge. */
        private void placeForward() {
            if (forward == null || beside == null) return;
            boolean left = ours != (container.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL);
            float past = beside.getWidth() + dp(4);
            forward.setTranslationX(slid + (left ? -past : past));
            forward.setTranslationY(beside.getTop() + (beside.getHeight() - forward.getHeight()) / 2f - forward.getTop());
        }

        /** "Edited" opens the earlier texts where this phone has any. A recycled label is reset either way. */
        private void bindHistory(NativeInbox.Message message, boolean wasEdited) {
            boolean listed = wasEdited && message.earlier > 0 && features != null;
            long bound = generation;
            edited.setOnClickListener(!listed ? null : view -> {
                if (bound == generation && container.bound == message) features.earlierTexts(message);
            });
            edited.setClickable(listed);
            edited.setFocusable(listed);
            edited.setMinimumHeight(listed ? dp(32) : 0);
            edited.setContentDescription(listed ? edited.getText() + ". Show edit history" : null);
        }

        private void bindReadable(NativeInbox.Message message, ReadableContent.Place shared,
                ReadableContent.Poll asked, ReadableContent.Contact person, String file, boolean opens, boolean selected,
                String said, String told) {
            boolean on = shared != null || asked != null || person != null || file != null;
            if (readable == null) {
                if (!on) return;
                readable = new ReadableCard(context, density);
                LinearLayout.LayoutParams below = new LinearLayout.LayoutParams(-2, -2);
                below.topMargin = dp(2);
                container.addView(readable, container.indexOfChild(body) + 1, below);
            }
            readable.setVisibility(on ? View.VISIBLE : View.GONE);
            long bound = generation;
            int ground = selected ? palette.selectionBubble : palette.incoming;
            if (shared != null) {
                String point = shared.geoUri();
                readable.place(shared, time.format(new Date(message.timestampMs)), palette, ground, said,
                        features == null ? null : () -> {
                            if (bound == generation && container.bound == message) features.openMap(point);
                        });
            } else if (asked != null) {
                Polls.Poll votes = Polls.parse(message.poll);
                if (votes != null && votes.choices.size() != asked.options.size()) votes = null;
                readable.poll(asked, votes, palette, ground, said, features == null ? null : choice -> {
                    if (bound == generation && container.bound == message) features.pollVoters(choice);
                }, message.threadId, NativeInboxAdapter.this::readerFace, accent);
            } else if (person != null) {
                readable.contact(person, palette, ground, said, features == null ? null : which -> {
                    if (bound == generation && container.bound == message) features.contact(person, which);
                });
            } else if (file != null) {
                String then = (opens ? ". Tap to open" : ". Preview unavailable") + told;
                MediaFacts.Fact fact = features.fact(message, read -> {
                    if (bound == generation && container.bound == message)
                        readable.file(file.isEmpty() ? read.name : file, read.size, palette, ground, said, then);
                });
                readable.file(!file.isEmpty() || fact == null ? file : fact.name, fact == null ? 0 : fact.size,
                        palette, ground, said, then);
            } else {
                readable.removeAllViews();
            }
            readable.setContentDescription(null);
            readable.setOnClickListener(!on || fromOwner == null && file == null ? null : view -> {
                if (bound != generation) return;
                if (file != null && opens) features.openMedia(message);
                else if (fromOwner != null) toggleDetail(container.bound.id);
            });
            readable.setOnLongClickListener(!on ? null : view -> {
                if (bound != generation) return false;
                actions.accept(container.bound);
                return true;
            });
            readable.setClickable(on && (fromOwner != null || file != null));
            readable.setLongClickable(on);
        }

        /** The bubble of a voice message, in the colors the text bubble would have had. */
        private void bindVoice(NativeInbox.Message message, boolean voiced, boolean blue, boolean selected,
                String said, String told) {
            if (!voiced) {
                if (voice == null || voice.getVisibility() == View.GONE) return;
                voice.setVisibility(View.GONE);
                features.voiceBubble(voice, null, "", "");
                return;
            }
            if (voice == null) {
                voice = new VoiceBubble(context);
                container.addView(voice, container.indexOfChild(body),
                        new LinearLayout.LayoutParams(VoiceBubble.width(context), -2));
            }
            voice.setVisibility(View.VISIBLE);
            voice.style(blue ? accent : selected ? palette.selectionBubble : palette.incoming,
                    blue ? inkOnAccent() : palette.ink);
            paint();
            features.voiceBubble(voice, message, said, told);
            long bound = generation;
            voice.setOnClickListener(view -> {
                if (bound == generation) toggleDetail(container.bound.id);
            });
            View.OnLongClickListener hold = view -> {
                if (bound != generation) return false;
                actions.accept(container.bound);
                return true;
            };
            for (View part : new View[] {voice, voice.play, voice.speed}) part.setOnLongClickListener(hold);
        }

        /**
         * The quoted text, which opens the original. A missing or unsent original has none, since the store
         * gives no reply for it. {@code line} is what the heading above says.
         */
        private void bindQuote(NativeInbox.Message message, Reply reference, boolean brought, String line) {
            String excerpt = excerpt(reference);
            quote.setVisibility(reference == null ? View.GONE : View.VISIBLE);
            quote.setText(excerpt);
            long bound = generation;
            // A window of the local inbox never opens another; one of the signed-in chat is the chat.
            // The server's copy of an original that is not saved here has no ID, as there is nothing to open.
            boolean canOpen = reference != null && !reference.id.isEmpty() && (anchor == null || fromOwner != null);
            View.OnClickListener show = !canOpen ? null : v -> {
                if (bound == generation) openReply.accept(reference);
            };
            // They take the press the row would get, and a long one is about the reply, not what it quotes.
            View.OnLongClickListener hold = !canOpen ? null : v -> {
                if (bound != generation) return false;
                actions.accept(message);
                return true;
            };
            quoted = QuotedPicture.show(quoted, container, quote, features, fromOwner == null || brought ? null
                    : QuotedPicture.original(reference, reference == null ? null : among(reference.id), message.threadId));
            for (View part : new View[] {quote, quoted}) {
                if (part == null) continue;
                part.setOnClickListener(show);
                part.setOnLongClickListener(hold);
                part.setLongClickable(canOpen);
                part.setClickable(canOpen);
                part.setFocusable(canOpen);
                part.setContentDescription(reference == null ? null
                        : (canOpen ? "Open original message. " : "Reply. ") + line + ". " + excerpt);
            }
            // The heading is a second place to tap. TalkBack reads it with the quote instead.
            identity.setOnClickListener(show);
            identity.setOnLongClickListener(hold);
            identity.setLongClickable(canOpen);
            identity.setClickable(canOpen);
            identity.setFocusable(false);
            identity.setImportantForAccessibility(reference == null ? View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
                    : View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        /**
         * A recycled row starts from this sender's initial, so it never shows anyone else's picture while
         * theirs is read. Asking with no key lets go of the picture the row waited for.
         */
        private void bindPicture(NativeInbox.Message message, boolean shown) {
            if (!shown) {
                if (avatar.getVisibility() == View.GONE) return;
                avatar.setVisibility(View.GONE);
                avatar.setOnClickListener(null);
                avatar.setClickable(false);
                if (features != null) features.avatar(avatar, null);
                return;
            }
            circle.setColor(avatarColor(message.senderId));
            avatar.setBackground(circle);
            avatar.setText(initial(message.sender()));
            avatar.setVisibility(View.VISIBLE);
            // TalkBack reaches the same page from the chat's info.
            if (features != null) avatar.setOnClickListener(view ->
                    features.person(view, message.senderId, message.sender(), message.threadId));
            if (features != null) features.avatar(avatar, pictureKey(message.senderId, message.threadId));
        }

        private void bindCard(NativeInbox.Message message, boolean own, boolean selected, String said, String told) {
            LinkCard shown = message.unsent ? null : message.card;
            if (card == null) {
                if (shown == null) return;
                card = new LinkCardView(context, density);
                LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(-2, -2);
                place.topMargin = dp(2);
                container.addView(card, container.indexOfChild(body) + 1, place);
            }
            card.setVisibility(shown == null ? View.GONE : View.VISIBLE);
            // A recycled row lets go of the picture it was waiting for.
            if (features != null) features.cardPicture(card.picture, message);
            if (shown == null) {
                card.setOnClickListener(null);
                card.setOnLongClickListener(null);
                return;
            }
            card.bind(shown, selected ? palette.selectionBubble : palette.incoming, palette.ink, palette.secondary);
            card.setContentDescription(said + shown.describe() + told);
            long bound = generation;
            card.setOnClickListener(view -> {
                if (bound != generation) return;
                if (shown.openable()) { if (features != null) features.open(shown.url); }
                else if (fromOwner != null) {
                    toggleDetail(container.bound.id);
                }
            });
            card.setOnLongClickListener(view -> {
                if (bound != generation) return false;
                actions.accept(container.bound);
                return true;
            });
        }
    }

    /**
     * A centred grey line with no bubble, name or picture, and nothing to tap, hold or swipe. The text is
     * the server's and is shown as plain text: no links are made of it. A call that is over is a card instead.
     */
    private final class EventRow {
        final LinearLayout container = new LinearLayout(context);
        final TextView date = new TextView(context);
        final TextView line = new TextView(context);
        View card;
        CallCard call;

        EventRow() {
            container.setOrientation(LinearLayout.VERTICAL);
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setPadding(dp(24), dp(8), dp(24), dp(8));
            for (TextView text : new TextView[]{ date, line }) {
                text.setTextSize(12);
                text.setTextColor(palette.muted);
                text.setGravity(Gravity.CENTER);
                container.addView(text, new LinearLayout.LayoutParams(-1, -2));
            }
            date.setPadding(0, dp(8), 0, dp(8));
            container.setTag(this);
        }

        void bind(NativeInbox.Message message, NativeInbox.Message previous) {
            // It can be the first row after a long gap, so it carries the time heading like a message.
            boolean stamp = previous == null || message.timestampMs - previous.timestampMs >= TIME_GAP_MS;
            date.setTextColor(onGround(palette.muted));
            line.setTextColor(onGround(palette.muted));
            date.setVisibility(stamp ? View.VISIBLE : View.GONE);
            date.setText(stamp ? headingTime(message.timestampMs) : "");
            line.setText(message.body);
            boolean called = CallCard.shows(message);
            line.setVisibility(called ? View.GONE : View.VISIBLE);
            if (called) bindCall(message);
            else if (call != null) call.setVisibility(View.GONE);
            if (card != null) container.removeView(card);
            if (card instanceof PollCard) ((PollCard) card).release();
            card = features == null || message.poll == null ? null
                    : features.pollCard(message.threadId, message.poll, NativeInboxAdapter.this::readerFace, accent);
            // A wide screen leaves the card narrower than the row.
            container.setGravity(Gravity.CENTER_HORIZONTAL);
            if (card != null) container.addView(card, new LinearLayout.LayoutParams(-1, -2));
            line.setPadding(0, 0, 0, card == null ? 0 : dp(8));
        }

        private void bindCall(NativeInbox.Message message) {
            boolean mine = mine(message);
            if (call == null) {
                container.addView(call = new CallCard(context), new LinearLayout.LayoutParams(dp(224), -2));
                container.setClipToPadding(false);
            }
            LinearLayout.LayoutParams place = (LinearLayout.LayoutParams) call.getLayoutParams();
            place.gravity = mine ? Gravity.END : Gravity.START;
            // In line with the bubbles above and below: past the pictures on their side. The row itself has 24 already.
            place.setMarginStart(mine ? 0 : dp(16 + GUTTER_DP - 24));
            place.setMarginEnd(mine ? dp(16 - 24) : 0);
            call.setLayoutParams(place);
            call.setVisibility(View.VISIBLE);
            call.bind(message, mine, headingTime(message.timestampMs), palette);
            call.again.setVisibility(features == null ? View.GONE : View.VISIBLE);
            call.again.setOnClickListener(view -> features.call(message.threadId, CallCard.video(message)));
        }
    }

    /** The other side's bubble with three moving dots, where their message will appear. */
    private final class TypingRow {
        final LinearLayout container = new LinearLayout(context);
        final TextView avatar = new TextView(context);
        final GradientDrawable circle = new GradientDrawable();
        final GradientDrawable bubble = new GradientDrawable();
        final TypingDots dots = new TypingDots(context);

        TypingRow() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setGravity(Gravity.BOTTOM);
            container.setPaddingRelative(dp(16), dp(6), dp(16), dp(2));
            circle.setCornerRadius(dp(PICTURE_DP / 2));
            avatar.setGravity(Gravity.CENTER);
            avatar.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 13);
            avatar.setTextColor(Color.WHITE);
            avatar.setIncludeFontPadding(false);
            avatar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams gutter = new LinearLayout.LayoutParams(dp(PICTURE_DP), dp(PICTURE_DP));
            gutter.setMarginEnd(dp(GUTTER_DP - PICTURE_DP));
            container.addView(avatar, gutter);
            bubble.setCornerRadius(dp(18));
            bubble.setColor(palette.incoming);
            dots.setBackground(bubble);
            dots.color(palette.muted);
            dots.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            container.addView(dots, new LinearLayout.LayoutParams(dp(58), dp(38)));
            container.setFocusable(true);
            container.setTag(this);
        }

        void bind(Typist who) {
            // Only a group names who types; in a one-to-one the gutter stays empty.
            boolean named = who.names.length > 0;
            String name = named ? who.names[0].trim() : "";
            avatar.setVisibility(named ? View.VISIBLE : View.INVISIBLE);
            if (named) {
                circle.setColor(avatarColor(who.sender == null ? name : who.sender));
                avatar.setBackground(circle);
                avatar.setText(initial(name));
            }
            if (features != null) {
                features.avatar(avatar, named && who.sender != null ? pictureKey(who.sender, who.thread) : null);
            }
            container.setContentDescription(who.said());
            // A row taken up again can keep its old picture: drawing it starts the dots.
            dots.invalidate();
        }
    }

    /** The message itself, or the line the chat list uses for what was sent, and its caption. */
    private static String said(NativeSendFlow.Waiting row) {
        if (row.thing == null) return row.words;
        int kind;
        switch (row.thing) {
            case PHOTO: kind = NativeInbox.KIND_IMAGE; break;
            case VIDEO: kind = NativeInbox.KIND_VIDEO; break;
            case GIF: kind = NativeInbox.KIND_GIF; break;
            case VOICE: kind = NativeInbox.KIND_VOICE; break;
            case AUDIO: kind = NativeInbox.KIND_AUDIO; break;
            case STICKER: kind = NativeInbox.KIND_STICKER; break;
            case LOCATION: kind = NativeInbox.KIND_LOCATION; break;
            case ONCE_PHOTO: return NativeInbox.Message.placeholder(NativeInbox.KIND_ONCE_PHOTO);
            case ONCE_VIDEO: return NativeInbox.Message.placeholder(NativeInbox.KIND_ONCE_VIDEO);
            default: kind = NativeInbox.KIND_DOCUMENT;
        }
        String line = row.unsent() ? null : NativeInbox.Message.sentLine(kind, "You");
        // An audio file has no sentence of its own, and what never left was not sent.
        if (line == null) line = NativeInbox.Message.placeholder(kind);
        return row.words.isEmpty() ? line : line + "\n" + row.words;
    }

    /**
     * A new message of ours whose saved row is not shown yet: its words or what it is, and the ring of
     * how far it got. Laid out as the saved message will be, so that taking its place moves as little as
     * possible. It opens nothing; only one that never left offers anything.
     */
    private final class WaitingRow {
        final LinearLayout container = new LinearLayout(context);
        final TextView date = new TextView(context);
        final TextView identity = new TextView(context);
        final TextView quote = new TextView(context);
        final TextView body = new TextView(context);
        final ThemedBubble bubble = new ThemedBubble();
        /** A sticker, photo or video on its way shows itself instead, with how far it is over it. */
        final ImageView picture = new ImageView(context);
        final SendRing ring = new SendRing(context);
        final FrameLayout frame = new FrameLayout(context);
        /** The same in words, for a file without a picture. */
        final TextView under = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        private QuotedPicture quoted;
        private NativeSendFlow.Waiting shown;
        private final Runnable tell = this::tell;
        final StateMark mark = new StateMark(context);
        final TextView failed = new TextView(context);

        WaitingRow() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setOrientation(LinearLayout.VERTICAL);
            container.setGravity(Gravity.END);
            container.setClipToPadding(false);
            date.setGravity(Gravity.CENTER);
            date.setTextColor(palette.subtle);
            date.setTextSize(12);
            // The time stays in the middle of the screen.
            date.setPaddingRelative(0, dp(8), dp(16 - OWN_END_DP), dp(8));
            container.addView(date, new LinearLayout.LayoutParams(-1, -2));
            identity.setTextSize(12);
            identity.setPadding(dp(12), dp(4), dp(12), dp(4));
            identity.setTextColor(palette.muted);
            identity.setTextAlignment(View.TEXT_ALIGNMENT_VIEW_END);
            container.addView(identity, new LinearLayout.LayoutParams(-1, -2));
            GradientDrawable quoted = new GradientDrawable();
            quoted.setColor(palette.quote);
            quoted.setCornerRadius(dp(18));
            quote.setBackground(quoted);
            quote.setTextSize(14);
            quote.setTextColor(palette.muted);
            quote.setMaxWidth(dp(300));
            quote.setMaxLines(3);
            quote.setEllipsize(TextUtils.TruncateAt.END);
            quote.setPadding(dp(12), dp(8), dp(12), dp(16));
            LinearLayout.LayoutParams behind = new LinearLayout.LayoutParams(-2, -2);
            behind.bottomMargin = -dp(8);
            container.addView(quote, behind);
            bubble.setCornerRadius(dp(18));
            body.setBackground(bubble);
            body.setPadding(dp(12), dp(8), dp(12), dp(8));
            body.setMaxWidth(dp(304));
            frame.addView(picture, new FrameLayout.LayoutParams(-1, -1));
            frame.addView(ring, new FrameLayout.LayoutParams(dp(SendRing.SIZE_DP), dp(SendRing.SIZE_DP), Gravity.CENTER));
            container.addView(frame, new LinearLayout.LayoutParams(dp(STICKER_DP), dp(STICKER_DP)));
            container.addView(body, new LinearLayout.LayoutParams(-2, -2));
            under.setTextSize(12);
            under.setTextColor(palette.muted);
            under.setGravity(Gravity.CENTER_VERTICAL);
            under.setMinHeight(dp(48));
            under.setPadding(dp(12), 0, dp(4), 0);
            under.setOnClickListener(view -> {
                if (shown != null && shown.trip != null && shown.trip.stoppable()) shown.trip.stop();
            });
            container.addView(mark, underneath());
            failed.setText(UNSENT);
            failed.setTextSize(14);
            failed.setTextColor(palette.danger);
            failed.setPadding(0, dp(4), dp(4), dp(4));
            container.addView(failed, new LinearLayout.LayoutParams(-2, -2));
            container.addView(under, new LinearLayout.LayoutParams(-2, -2));
            container.setTag(this);
        }

        void bind(int position) {
            NativeSendFlow.Waiting row = alone.get(position - saved());
            // What the row above was, for the same time heading and grouping the saved message will get.
            NativeSendFlow.Waiting before = position > saved() ? alone.get(position - saved() - 1) : null;
            NativeInbox.Message above = before == null && !messages.isEmpty() ? messages.get(0) : null;
            long gap = before != null ? row.sentAtMs - before.sentAtMs
                    : above != null ? row.sentAtMs - above.timestampMs : Long.MAX_VALUE;
            boolean start = gap >= GROUP_GAP_MS || above != null && (above.event() || !mine(above));
            boolean stamp = gap >= TIME_GAP_MS;
            date.setVisibility(stamp ? View.VISIBLE : View.GONE);
            date.setText(stamp ? headingTime(row.sentAtMs) : "");
            container.setPaddingRelative(dp(16), dp(start ? 6 : 0), dp(OWN_END_DP), dp(2));
            NativeInbox.Message answered = null;
            for (NativeInbox.Message message : messages) {
                if (message.id.equals(row.reply)) answered = message;
            }
            identity.setVisibility(answered == null ? View.GONE : View.VISIBLE);
            quote.setVisibility(answered == null ? View.GONE : View.VISIBLE);
            String name = answered == null || answered.senderName == null ? "" : answered.senderName.trim();
            identity.setText(answered == null ? "" : "\u21aa You replied to "
                    + (mine(answered) ? "yourself" : name.isEmpty() ? "a message" : name));
            String excerpt = answered == null ? "" : Reply.from(answered).excerpt.replace('\n', ' ');
            quote.setText(answered != null && excerpt.isEmpty() ? "Attachment" : excerpt);
            quoted = QuotedPicture.show(quoted, container, quote, features, answered == null ? null
                    : QuotedPicture.original(Reply.from(answered), answered, answered.threadId));
            if (quoted != null) quoted.setContentDescription(quote.getText());
            String said = said(row);
            boolean big = row.thing == null && EmojiText.isBig(said);
            bubble.setColor(big ? 0 : accent);
            bubble.shade(big || look == null ? null : ownShade);
            body.setTextSize(big ? 16 * EmojiText.bigScale(row.heldSize) : 16);
            body.setTextColor(big ? onGround(palette.ink) : look == null ? inkOnAccent() : look.own.ink);
            body.setText(DrawnFace.marked(said));
            body.setContentDescription("You. " + said + (row.unsure() ? ". " + UNSURE : row.unsent() ? ". " + UNSENT
                    : row.later() ? ". " + LATER : row.confirmed() ? ". Sent" : ". Sending"));
            boolean drawn = row.picture instanceof Drawable, file = drawn && row.thing != NativeSendFlow.Thing.STICKER;
            boolean captioned = file && !row.words.isEmpty();
            if (captioned) body.setText(DrawnFace.marked(row.words));
            body.setVisibility(drawn && !captioned ? View.GONE : View.VISIBLE);
            frame.setVisibility(drawn ? View.VISIBLE : View.GONE);
            if (drawn) size((Drawable) row.picture, file, captioned);
            boolean going = row.trip != null && !row.unsent() && !row.confirmed();
            ring.show(file && (going || row.thing == NativeSendFlow.Thing.VIDEO) ? row : null, going);
            shown = going && !drawn ? row : null;
            under.setVisibility(View.GONE);
            tell();
            if (picture.getDrawable() != row.picture) {
                picture.setImageDrawable(drawn ? (Drawable) row.picture : null);
                if (picture.getDrawable() instanceof Animatable && ValueAnimator.areAnimatorsEnabled())
                    ((Animatable) picture.getDrawable()).start();
            }
            picture.setContentDescription(body.getContentDescription());
            showMark(mark, row.confirmed() ? StateMark.SENT : StateMark.SENDING);
            // One line for a run on its way: it stands under the last.
            boolean waits = row.later() && last(row);
            mark.setVisibility(row.unsent() || waits || !last(row) ? View.GONE : View.VISIBLE);
            failed.setText(waits ? LATER : row.unsure() ? UNSURE : UNSENT);
            failed.setTextColor(waits ? onGround(palette.muted) : palette.danger);
            failed.setVisibility(row.unsent() || waits ? View.VISIBLE : View.GONE);
            View.OnClickListener choose = row.unsent() || row.later() ? view -> unsent.accept(row) : null;
            for (View part : new View[] {body, picture, failed}) {
                part.setOnClickListener(choose);
                part.setClickable(choose != null);
            }
            date.setTextColor(onGround(palette.subtle));
            identity.setTextColor(onGround(palette.muted));
            dressQuote(quote);
        }

        /** As large and as round as the saved message will be. */
        private void size(Drawable drawn, boolean file, boolean captioned) {
            int side = dp(STICKER_DP);
            int[] box = !file ? new int[] {side, side} : ScreenParts.box(drawn.getIntrinsicWidth(), drawn.getIntrinsicHeight(),
                    Math.min(dp(260), context.getResources().getDisplayMetrics().widthPixels * 7 / 10), dp(320), dp(56),
                    new int[] {4, 3});
            LinearLayout.LayoutParams place = (LinearLayout.LayoutParams) frame.getLayoutParams();
            place.width = box[0];
            place.height = box[1];
            place.bottomMargin = captioned ? dp(4) : 0;
            frame.setLayoutParams(place);
            picture.setScaleType(file ? ImageView.ScaleType.CENTER_CROP : ImageView.ScaleType.FIT_CENTER);
            frame.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, android.graphics.Outline outline) {
                    outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), dp(14));
                }
            });
            frame.setClipToOutline(file);
        }

        /** Says how far a file without a picture is, once it takes long enough to be worth saying. */
        private void tell() {
            under.removeCallbacks(tell);
            NativeSendFlow.Waiting now = shown;
            if (now == null) return;
            long wait = now.sentAtMs + SendRing.QUIET_MS - System.currentTimeMillis();
            if (wait <= 0) {
                float part = now.trip.done();
                String words = (part < 0 ? "Sending\u2026" : "Sending\u2026 " + (int) (part * 100) + "%")
                        + (now.trip.stoppable() ? " \u00b7 Cancel" : "");
                if (!words.contentEquals(under.getText())) under.setText(words);
                under.setTextColor(onGround(palette.muted));
                under.setVisibility(View.VISIBLE);
            }
            if (wait > 0 || container.isAttachedToWindow()) under.postDelayed(tell, wait > 0 ? Math.min(wait, SendRing.QUIET_MS) : 250);
        }
    }

    private final class PendingRow {
        final LinearLayout container = new LinearLayout(context);
        final TextView quote = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        final TextView body = new TextView(context);
        final TextView discard = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };

        PendingRow() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setOrientation(LinearLayout.VERTICAL);
            container.setGravity(Gravity.END);
            container.setPadding(dp(48), dp(8), dp(16), 0);
            GradientDrawable reference = new GradientDrawable();
            reference.setColor(palette.incoming);
            reference.setCornerRadius(dp(16));
            quote.setBackground(reference);
            quote.setTextColor(palette.secondary);
            quote.setTextSize(14);
            quote.setMaxWidth(dp(310));
            quote.setMaxLines(3);
            quote.setEllipsize(TextUtils.TruncateAt.END);
            quote.setPadding(dp(12), dp(8), dp(12), dp(8));
            container.addView(quote, new LinearLayout.LayoutParams(-2, -2));
            GradientDrawable bubble = new GradientDrawable();
            bubble.setColor(palette.outgoing);
            bubble.setCornerRadius(dp(18));
            body.setBackground(bubble);
            body.setTextColor(palette.inkOn(palette.outgoing));
            body.setTextSize(16);
            body.setMaxWidth(dp(304));
            body.setPadding(dp(12), dp(8), dp(12), dp(8));
            body.setTextIsSelectable(true);
            container.addView(body, new LinearLayout.LayoutParams(-2, -2));
            LinearLayout detail = new LinearLayout(context);
            detail.setGravity(Gravity.CENTER_VERTICAL | Gravity.END);
            TextView label = new TextView(context);
            label.setText("Unsent · On this device");
            label.setTextSize(14);
            label.setTextColor(palette.muted);
            label.setGravity(Gravity.END);
            detail.addView(label, new LinearLayout.LayoutParams(0, -2, 1));
            discard.setText("Remove");
            discard.setTextColor(palette.linkStrong);
            discard.setTextSize(14);
            discard.setFocusable(true);
            discard.setPadding(dp(12), dp(16), dp(4), dp(16));
            detail.addView(discard);
            container.addView(detail, new LinearLayout.LayoutParams(-1, -2));
            container.setTag(this);
        }
    }

    private int dp(int value) { return Math.round(value * density); }

    /** Marks a picture key that names a person, not a conversation. */
    static final String PERSON = "c:";

    /** An unencrypted one-to-one is named by the other person's ID: theirs is the header's picture. */
    private static String pictureKey(String person, String thread) {
        return person.equals(thread) ? thread : PERSON + person;
    }

    /** A run is one person's messages without a long pause or an event line between them. */
    private static String unreadLine(String date) { return date == null ? UNREAD : date + "\n" + UNREAD; }

    private boolean startsRun(NativeInbox.Message message, NativeInbox.Message previous) {
        return message.id.equals(firstUnread) || previous == null || previous.event() || message.timestampMs - previous.timestampMs >= GROUP_GAP_MS
                || !previous.senderId.equals(message.senderId);
    }

    /** Who sent on what, in Messenger's wording. */
    static String forwardLine(NativeInbox.Message message, String author) {
        int kind = message.wordKind();
        return author + " forwarded " + (kind == NativeInbox.KIND_GIF ? "a GIF" : kind == NativeInbox.KIND_VIDEO ? "a video"
                : kind == NativeInbox.KIND_IMAGE ? "an image" : "a message");
    }

    /** Who answered whom, in Messenger's wording. */
    private String replyLine(NativeInbox.Message message, Reply reference, boolean own, String author) {
        if (message.replyLine != null) return message.replyLine;
        boolean bumped = message.kind == NativeInbox.KIND_BUMPED;
        String did = bumped ? " bumped " : " replied to ";
        if (reference.sender.equals(message.senderId)) {
            if (bumped) return author + did + (own ? "your message" : "their message");
            return author + did + (own ? "yourself" : "themself");
        }
        if (!own && ownerId != null && ownerId.test(reference.sender)) return author + did + (bumped ? "your message" : "you");
        // A sender ID of the signed-in account is a number, and not a name to show.
        String name = reference.name != null && !reference.name.trim().isEmpty() ? reference.name.trim()
                : fromOwner == null && !reference.sender.isEmpty() ? reference.sender : null;
        if (name == null) return author + did + "a message";
        return author + did + name + (bumped ? "'s message" : "");
    }

    /** Whether a run of someone else's messages says whose it is: not in a chat called by that person's name. */
    private boolean names(NativeInbox.Message message) {
        return !message.threadId.equals(message.senderId) && !(fromOwner != null && message.sender().equals(chatName));
    }

    private static String excerpt(Reply reference) {
        return reference == null ? "" : reference.excerpt.isEmpty() ? "Attachment" : reference.excerpt.replace('\n', ' ');
    }

    /** The message with this ID where it is one of the rows here, or null. */
    private NativeInbox.Message among(String id) {
        for (NativeInbox.Message one : messages) if (one.id.equals(id)) return one;
        return null;
    }

    /** The first letter of a name, shown where there is no picture. */
    static String initial(String name) {
        return name.isEmpty() ? "?" : name.substring(0, name.offsetByCodePoints(0, 1)).toUpperCase(Locale.getDefault());
    }

    /** The colour behind a conversation's initial, shared with the header so the two agree. */
    static int avatarColor(String thread) {
        return AVATAR_COLORS[Math.floorMod(thread.hashCode(), AVATAR_COLORS.length)];
    }

    private static String kindLabel(int kind) {
        return kind == NativeInbox.KIND_STICKER ? "Sticker" : kind == NativeInbox.KIND_GIF ? "GIF" : kind == NativeInbox.KIND_VIDEO ? "Video or GIF" : "Photo";
    }

    /**
     * In the device's locale, with its 12 or 24 hour setting. Building a format is too slow for every
     * row of a scroll, so each is kept until {@link #forgetRowTimes}.
     */
    private String formatRowTime(RowTime.Kind kind, long timestampMs) {
        DateFormat format = rowTimes.get(kind);
        if (format == null) {
            Locale locale = Locale.getDefault();
            String skeleton = kind == RowTime.Kind.WEEKDAY ? "EEE" : kind == RowTime.Kind.MONTH_DAY ? "MMMd" : "yMMMd";
            format = kind == RowTime.Kind.TIME ? android.text.format.DateFormat.getTimeFormat(context)
                    : new SimpleDateFormat(android.text.format.DateFormat.getBestDateTimePattern(locale, skeleton), locale);
            rowTimes.put(kind, format);
        }
        return format.format(new Date(timestampMs));
    }

    /** For a new day or a resumed screen, where the hour setting, time zone or locale can have changed. */
    void forgetRowTimes() {
        rowTimes.clear();
        headingTimes.clear();
    }

    /** The time over a run of messages: the day in the chat list's short form, always with the hour. */
    String headingTime(long timestampMs) {
        return headingTime(timestampMs, System.currentTimeMillis());
    }

    String headingTime(long timestampMs, long nowMs) {
        // Local demo rows and tests can carry a time of zero, which still gets a date.
        RowTime.Kind day = RowTime.kind(Math.max(1, timestampMs), nowMs, ZoneId.systemDefault());
        if (day == RowTime.Kind.TIME) return formatRowTime(day, timestampMs);
        DateFormat format = headingTimes.get(day);
        if (format == null) {
            Locale locale = Locale.getDefault();
            String skeleton = (day == RowTime.Kind.WEEKDAY ? "EEE" : day == RowTime.Kind.MONTH_DAY ? "MMMd" : "yMMMd")
                    + (android.text.format.DateFormat.is24HourFormat(context) ? "Hm" : "hm");
            format = new SimpleDateFormat(android.text.format.DateFormat.getBestDateTimePattern(locale, skeleton), locale);
            headingTimes.put(day, format);
        }
        return format.format(new Date(timestampMs));
    }

    /** The signed-in inbox has separate recycled rows from the local demo and search results. */
    private final class WebRow {
        long binding;
        final SwipeRow container = new SwipeRow(context, density);
        final TextView avatar = new TextView(context);
        final GradientDrawable circle = new GradientDrawable();
        final TextView identity = new TextView(context);
        final TextView excerpt = new TextView(context);
        final TextView stamp = new TextView(context);
        final TextView unread = new TextView(context);
        final View pinSign = new View(context);
        final View muteSign = new View(context);
        final ReachSign reach = new ReachSign(context, density, NativeInboxAdapter.this::readerFace);
        /** Built once: a row turns it on and off. */
        PresenceDot dot;
        /** As {@link Presence#minutes}. */
        private int active = -1;
        private int nameEnd;
        final Typeface bold = Typeface.create("sans-serif", Typeface.BOLD);
        final Typeface normal = Typeface.create("sans-serif", Typeface.NORMAL);
        final Typeface medium = Typeface.create("sans-serif-medium", Typeface.NORMAL);

        WebRow() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setGravity(Gravity.CENTER_VERTICAL);
            container.setPadding(dp(16), dp(8), dp(16), dp(8));
            container.setFocusable(true);
            circle.setCornerRadius(dp(28));
            avatar.setBackground(circle);
            avatar.setGravity(Gravity.CENTER);
            avatar.setTypeface(medium);
            avatar.setTextSize(22);
            avatar.setTextColor(Color.WHITE);
            container.addView(avatar, new LinearLayout.LayoutParams(dp(56), dp(56)));
            LinearLayout lines = new LinearLayout(context);
            lines.setOrientation(LinearLayout.VERTICAL);
            lines.setPaddingRelative(dp(16), 0, 0, 0);
            identity.setTextSize(16);
            ScreenParts.fromStart(identity);
            ScreenParts.fromStart(excerpt);
            identity.setTextColor(palette.ink);
            identity.setMaxLines(1);
            identity.setEllipsize(TextUtils.TruncateAt.END);
            LinearLayout heading = new LinearLayout(context);
            heading.setGravity(Gravity.CENTER_VERTICAL);
            heading.addView(identity, new LinearLayout.LayoutParams(0, -2, 1));
            muteSign.setBackground(new MuteSign(palette.subtle, density));
            // The row says "Messages muted" itself.
            muteSign.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams mutePlace = new LinearLayout.LayoutParams(dp(16), dp(16));
            mutePlace.setMarginStart(dp(4));
            heading.addView(muteSign, mutePlace);
            lines.addView(heading, new LinearLayout.LayoutParams(-1, -2));
            LinearLayout detail = new LinearLayout(context);
            detail.setGravity(Gravity.CENTER_VERTICAL);
            excerpt.setTextSize(14);
            excerpt.setMaxLines(1);
            excerpt.setEllipsize(TextUtils.TruncateAt.END);
            detail.addView(excerpt, new LinearLayout.LayoutParams(0, -2, 1));
            stamp.setTextSize(12);
            stamp.setTextColor(palette.subtle);
            stamp.setPaddingRelative(dp(8), 0, 0, 0);
            heading.addView(stamp, new LinearLayout.LayoutParams(-2, -2));
            LinearLayout.LayoutParams reachPlace = new LinearLayout.LayoutParams(-2, -2);
            reachPlace.setMarginStart(dp(8));
            detail.addView(reach, reachPlace);
            lines.addView(detail, new LinearLayout.LayoutParams(-1, -2));
            container.addView(lines, new LinearLayout.LayoutParams(0, -2, 1));
            pinSign.setBackground(new MessageActionIcon(MessageActions.Action.PIN, palette.subtle, dp(18)));
            // The row says "Pinned" itself.
            pinSign.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            GradientDrawable dot = new GradientDrawable();
            dot.setColor(palette.dot);
            dot.setCornerRadius(dp(6));
            unread.setBackground(dot);
            LinearLayout.LayoutParams dotPlace = new LinearLayout.LayoutParams(dp(12), dp(12));
            dotPlace.setMarginStart(dp(8));
            container.addView(unread, dotPlace);
            LinearLayout.LayoutParams pinPlace = new LinearLayout.LayoutParams(dp(18), dp(18));
            pinPlace.setMarginStart(dp(8));
            container.addView(pinSign, pinPlace);
            container.setTag(this);
        }

        private int activeMinutes() { return features == null ? -1 : features.activeMinutes(shown.threadId); }

        private void showDot() {
            boolean rtl = container.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL;
            if (active == 0 && dot == null) dot = new PresenceDot(palette.background, density, rtl);
            avatar.setForeground(active < 0 ? null : active == 0 ? dot
                    : new AgoBadge(active, palette.background, density, rtl));
        }

        /** Only the dot and what TalkBack says of it: nothing else of the row is bound again. */
        void presence() {
            if (shown == null || shownGeneration != generation || activeMinutes() == active) return;
            int before = active;
            active = activeMinutes();
            showDot();
            String said = container.getContentDescription().toString();
            container.setContentDescription(said.substring(0, nameEnd) + Presence.spoken(active)
                    + said.substring(nameEnd + Presence.spoken(before).length()));
        }

        private NativeInbox.Message shown;
        private long shownGeneration;
        private boolean writing;

        /** A row from before the last submit is bound again by the list itself. */
        void retype() {
            if (shown != null && shownGeneration == generation && writing != typing.contains(shown.threadId))
                bind(shown);
        }

        void bind(NativeInbox.Message row) {
            shown = row;
            shownGeneration = generation;
            writing = typing.contains(row.threadId);
            String title = NativeWebInbox.title(row);
            boolean fresh = row.unread > 0 || row.marked;
            circle.setColor(avatarColor(row.threadId));
            avatar.setBackground(circle);
            avatar.setText(initial(title));
            if (features != null) features.avatar(avatar, row.threadId);
            boolean muted = row.chatMuted || features != null && features.muted(row.threadId);
            identity.setText(title);
            muteSign.setVisibility(muted ? View.VISIBLE : View.GONE);
            identity.setTypeface(fresh ? bold : medium);
            String preview = writing ? NativeWebInbox.TYPING : NativeWebInbox.preview(row, mine(row));
            excerpt.setText(preview);
            excerpt.setTypeface(fresh ? bold : normal);
            excerpt.setTextColor(fresh ? palette.ink : palette.subtle);
            String when = RowTime.text(row.timestampMs, System.currentTimeMillis(), ZoneId.systemDefault(),
                    NativeInboxAdapter.this::formatRowTime);
            stamp.setText(when);
            unread.setVisibility(fresh ? View.VISIBLE : View.GONE);
            pinSign.setVisibility(row.chatPinned ? View.VISIBLE : View.GONE);
            // A chat marked unread has its dot, and someone writing or a reaction is news enough.
            boolean ours = mine(row) && row.hasMessages && !fresh && !writing && row.reacted == null;
            reach.show(row, ours);
            String reached = ReachSign.said(row, ours);
            active = activeMinutes();
            nameEnd = title.length();
            showDot();
            String rest = (row.chatPinned ? ". " + ChatDetails.PINNED : "") + (muted ? ". Messages muted" : "") + (row.encrypted ? ". End-to-end encrypted" : "")
                    + (row.unread > 0 ? ". " + row.unread + " unread" : row.marked ? ". Marked unread" : "") + ". ";
            container.setContentDescription(title + Presence.spoken(active) + rest + preview
                    + (preview.endsWith(".") ? " " : ". ") + (reached == null ? "" : reached + ". ") + when);
            long bound = generation;
            long mine = ++binding;
            if (!writing && drafts != null && showDraft.getAsBoolean()) {
                drafts.preview(row.encrypted, row.threadId, text -> {
                    if (text == null || bound != generation || binding != mine || !showDraft.getAsBoolean()) return;
                    String label = ChatDrafts.label(text);
                    excerpt.setText(label);
                    excerpt.setTextColor(palette.danger);
                    reach.show(row, false);
                    container.setContentDescription(title + Presence.spoken(active) + rest + label + ". " + when);
                });
            }
            container.setOnClickListener(view -> {
                if (bound == generation) open.accept(row);
            });
            container.setOnLongClickListener(features == null ? null : view -> {
                if (bound != generation) return false;
                actions.accept(row);
                return true;
            });
            container.setLongClickable(features != null);
            bindSwipe(row, fresh, bound);
        }

        /** A swipe opens the long press menu. TalkBack names the menu's actions on the row itself. */
        private void bindSwipe(NativeInbox.Message row, boolean fresh, long bound) {
            if (features == null) {
                container.bind(null, null, new SwipeRow.Act[0], new String[0]);
                return;
            }
            // An encrypted chat cannot be archived.
            SwipeRow.Act[] acts = row.encrypted
                    ? new SwipeRow.Act[] {SwipeRow.Act.MUTE, SwipeRow.Act.MARK, SwipeRow.Act.DELETE}
                    : new SwipeRow.Act[] {SwipeRow.Act.MUTE, SwipeRow.Act.MARK,
                            archivedList ? SwipeRow.Act.UNARCHIVE : SwipeRow.Act.ARCHIVE, SwipeRow.Act.DELETE};
            String[] labels = new String[acts.length];
            labels[0] = features.muted(row.threadId) ? "Unmute" : "Mute";
            labels[1] = fresh ? ChatDetails.MARK_READ : "Mark as unread";
            // Each label comes from its own act's option, so a label and what it does cannot drift apart.
            for (int i = 2; i < acts.length; i++) labels[i] = ChatDetails.label(acts[i].option);
            container.bind(() -> {
                if (bound == generation) actions.accept(row);
            }, act -> {
                if (bound == generation && listAction != null) listAction.accept(row, act);
            }, acts, labels);
        }
    }

    private final class Row {
        final Typeface normal = Typeface.create("sans-serif", Typeface.NORMAL);
        final Typeface bold = Typeface.create("sans-serif", Typeface.BOLD);
        final LinearLayout container = new LinearLayout(context);
        final TextView identity = new TextView(context);
        final TextView body = new TextView(context);

        Row() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setOrientation(LinearLayout.VERTICAL);
            int horizontal = Math.round(18 * density);
            int vertical = Math.round(12 * density);
            container.setPadding(horizontal, vertical, horizontal, vertical);
            container.setFocusable(true);
            identity.setTextColor(palette.ink);
            identity.setTextSize(14);
            ScreenParts.fromStart(identity);
            ScreenParts.fromStart(body);
            identity.setTypeface(bold);
            identity.setMaxLines(2);
            identity.setEllipsize(TextUtils.TruncateAt.END);
            body.setTextSize(14);
            body.setMaxLines(3);
            body.setEllipsize(TextUtils.TruncateAt.END);
            container.addView(identity, new LinearLayout.LayoutParams(-1, -2));
            container.addView(body, new LinearLayout.LayoutParams(-1, -2));
            container.setTag(this);
        }
    }
}
