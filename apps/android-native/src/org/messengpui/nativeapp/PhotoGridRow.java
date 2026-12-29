package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.widget.AbsListView;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Pictures that were sent together, as one row of the chat, laid out as Messenger does. Two or three are square
 * cards that step from side to side, each its own message with its own tap, long press, reactions, mark and words
 * for TalkBack. More are a pile with the first in front: a tap opens a page of them all, and anything else is for
 * the one in front.
 */
final class PhotoGridRow {
    /** The side of a card, how far one is below the one before, and how far they step aside. */
    private static final int CARD_DP = 160, STEP_DP = 140, ASIDE_DP = 56, CORNER_DP = 18;
    /** The room around the front card of a pile, for those behind it. */
    private static final int PILE_TOP_DP = 22, PILE_SIDE_DP = 17;
    /** Where each card of a pile lies from the front one, across and down, and how far it is turned. */
    private static final int[][] LIES = {{0, 0, 0}, {-11, -4, -4}, {12, -12, 4}, {3, -16, -4}};
    private static final int PICTURE_DP = 28, GUTTER_DP = 36, READER_DP = 14, READER_END_DP = 12;

    /** What the chat list lends a row. */
    interface Host {
        NativeInboxView.Features features();
        Palette palette();
        int accent();
        /** The color of words on the accent. */
        default int ink() { return Color.WHITE; }
        /** What the row lays behind itself. */
        default int ground() { return palette().background; }
        /** The color of words straight on the chat's ground, which a theme can change. */
        default int words(int usual) { return usual; }
        /** Counts the rows submitted: a press on a row bound before the last one does nothing. */
        long generation();
        void open(NativeInbox.Message message);
        void openSet(List<NativeInbox.Message> set);
        void actions(NativeInbox.Message message);
        /** Below 0 when the message takes no reply now. */
        long replyGeneration(NativeInbox.Message message);
        void reply(NativeInbox.Message message);
        /** The state mark a message carries, or null. */
        Integer mark(String id);
        /** The mark under the last thing on its way, or null. */
        Integer mark(NativeSendFlow.Waiting row);
        /** How strongly a message is lit, or below 0 when it is not. */
        float lit(String id);
        /** A sender's picture, or with a null message a view that waits for none. */
        void face(TextView view, NativeInbox.Message message);
        /** A reader's picture, or with a null ID a view that waits for none. */
        void reader(TextView view, String id, String name, String thread);
    }

    /** What the row says about its place in the chat. */
    static final class Info {
        boolean start, own;
        /** The time above the row, and the sender's name over the picture; each null for none. */
        String date, name;
        /** The sender's name as TalkBack says it before a picture, or empty. */
        String said = "";
        /** What was written with pictures that are one message on its way, or empty. */
        String words = "";
        /** Whose picture stands beside this row, or null. */
        NativeInbox.Message face;
        /** The room at the row's start and end. */
        int side, end;
    }

    /** The view a picture is decoded into. */
    private static final class Picture extends ImageView implements PhotoRuns.Cell {
        Picture(Context context) { super(context); }
    }

    /** A frame and a picture. Everything over the picture is built for the first message that needs it. */
    private final class Tile {
        final FrameLayout frame = new FrameLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        final Picture picture = new Picture(context);
        /** In place of a picture that was unsent, or that there is none to show of. */
        private TextView label;
        private TextView pinned;
        private TextView reactions;
        private StateMark mark;
        private GradientDrawable pill;
        private SendRing ring;
        NativeInbox.Message message;

        Tile() {
            frame.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, android.graphics.Outline outline) {
                    outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), dp(CORNER_DP));
                }
            });
            frame.setClipToOutline(true);
            picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
            frame.addView(picture, new FrameLayout.LayoutParams(-1, -1));
        }

        private void label(String words) {
            if (label == null) {
                if (words == null) return;
                label = new TextView(context);
                label.setGravity(Gravity.CENTER);
                label.setTextSize(12);
                label.setTextColor(host.palette().muted);
                label.setPadding(dp(4), dp(4), dp(4), dp(4));
                label.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                frame.addView(label, 0, new FrameLayout.LayoutParams(-1, -1));
            }
            label.setVisibility(words == null ? View.GONE : View.VISIBLE);
            label.setText(words == null ? "" : words);
        }

        private void pinned(boolean pin) {
            if (pinned == null) {
                if (!pin) return;
                pinned = new TextView(context);
                GradientDrawable ground = new GradientDrawable();
                ground.setColor(host.palette().background);
                ground.setCornerRadius(dp(8));
                pinned.setBackground(ground);
                pinned.setTextSize(11);
                pinned.setTextColor(host.palette().muted);
                pinned.setPadding(dp(4), dp(1), dp(4), dp(1));
                pinned.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                FrameLayout.LayoutParams corner = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.START);
                corner.topMargin = dp(4);
                corner.setMarginStart(dp(4));
                frame.addView(pinned, corner);
            }
            pinned.setVisibility(pin ? View.VISIBLE : View.GONE);
            pinned.setText(pin ? "Pinned" : "");
        }

        private void mark(Integer state) {
            if (mark == null) {
                if (state == null) return;
                mark = new StateMark(context);
                GradientDrawable disc = new GradientDrawable();
                disc.setShape(GradientDrawable.OVAL);
                disc.setColor(host.palette().background);
                mark.setBackground(disc);
                FrameLayout.LayoutParams far = new FrameLayout.LayoutParams(dp(StateMark.SIZE_DP),
                        dp(StateMark.SIZE_DP), Gravity.BOTTOM | Gravity.END);
                far.bottomMargin = dp(4);
                far.setMarginEnd(dp(4));
                frame.addView(mark, far);
            }
            mark.setVisibility(state == null ? View.GONE : View.VISIBLE);
            if (state != null) mark.show(state, host.accent(), host.palette().background);
        }

        /** How far one on its way is, over its picture. */
        private void ring(NativeSendFlow.Waiting row) {
            if (ring == null) {
                if (row == null) return;
                ring = new SendRing(context);
                frame.addView(ring, new FrameLayout.LayoutParams(dp(SendRing.SIZE_DP), dp(SendRing.SIZE_DP), Gravity.CENTER));
            }
            boolean under = row != null && row.trip != null && !row.confirmed();
            ring.show(row != null && (under || row.thing == NativeSendFlow.Thing.VIDEO) ? row : null, under);
        }

        /** A picture on its way. In a pile only the front one says so, for {@code last}, the last to go. */
        void go(NativeSendFlow.Waiting row, NativeSendFlow.Waiting last, String which, boolean front) {
            empty();
            frame.setVisibility(View.VISIBLE);
            picture.setImageDrawable((Drawable) row.picture);
            picture.setVisibility(View.VISIBLE);
            label(null);
            pinned(false);
            bindReactions(null, null);
            ring(front ? row : null);
            Integer state = front ? host.mark(last) : null;
            mark(state);
            frame.setImportantForAccessibility(front ? View.IMPORTANT_FOR_ACCESSIBILITY_YES : View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            if (!front) return;
            frame.setContentDescription(which + ". You. " + (row.confirmed() ? "Sent" : "Sending"));
            frame.setFocusable(true);
        }

        /** Nothing is shown here: no late picture may land, and no press reaches a message. */
        void empty() {
            message = null;
            picture.setTag(null);
            picture.setImageDrawable(null);
            picture.setForeground(null);
            frame.setForeground(null);
            frame.setContentDescription(null);
            frame.setOnClickListener(null);
            frame.setOnLongClickListener(null);
            frame.setClickable(false);
            frame.setLongClickable(false);
            frame.setFocusable(false);
            frame.setVisibility(View.GONE);
        }

        /** The picture itself, or the words in place of it. True when there is one. */
        private boolean draw(NativeInbox.Message next, int edge) {
            message = next;
            ring(null);
            frame.setVisibility(View.VISIBLE);
            GradientDrawable ground = new GradientDrawable();
            ground.setColor(host.palette().surface);
            frame.setBackground(ground);
            NativeInboxView.Features features = host.features();
            boolean shown = features.preview(picture, next, edge, features.mediaStamp(next));
            if (!shown) {
                picture.setTag(null);
                picture.setImageDrawable(null);
                picture.setForeground(null);
            }
            picture.setVisibility(shown ? View.VISIBLE : View.GONE);
            label(shown ? null : video(next) ? "🎥 Video" : "📷 Photo");
            return shown;
        }

        /** One of a pile that is not in front: only its edges can be seen. */
        void behind(NativeInbox.Message next, List<NativeInbox.Message> set, int edge) {
            draw(next, edge);
            pinned(false);
            bindReactions(next, null);
            mark(null);
            frame.setContentDescription(null);
            frame.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            long bound = host.generation();
            frame.setOnClickListener(view -> { if (bound == host.generation()) host.openSet(set); });
            hold(set.get(0), bound);
            frame.setFocusable(false);
        }

        private void hold(NativeInbox.Message next, long bound) {
            frame.setOnLongClickListener(view -> {
                if (bound != host.generation()) return false;
                host.actions(next);
                return true;
            });
        }

        /** @param pile whether this card stands for all of the set */
        void show(NativeInbox.Message next, Info info, String which, boolean pile, int edge) {
            List<NativeInbox.Message> set = PhotoGridRow.this.set;
            NativeInboxView.Features features = host.features();
            boolean shown = draw(next, edge);
            // The front card says what is known of any behind it.
            NativeInbox.Message reacted = next, marked = next;
            boolean pin = next.pinned;
            if (pile) {
                for (NativeInbox.Message one : set) {
                    if (reacted.reactions == null) reacted = one;
                    if (host.mark(one.id) != null) marked = one;
                    pin |= one.pinned;
                }
            }
            pinned(pin);
            String told = bindReactions(reacted, reacted.reactions);
            mark(pile && !going.isEmpty() ? host.mark(going.get(going.size() - 1)) : host.mark(marked.id));
            String reached = !info.own ? null : NativeE2eeText.reached(marked.seenBy, marked.seen, marked.delivered);
            String who = which + (info.said.isEmpty() ? "" : ". " + info.said);
            String after = (pin ? ". Pinned" : "") + told + (reached == null ? "" : ". " + reached);
            // Data saving may have left the picture for a tap. A pile opens its page at once, as ever.
            boolean waits = shown && !pile && features.waitsForTap(picture);
            frame.setContentDescription(who + (waits ? ". Tap to load" : "") + after);
            frame.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            long bound = host.generation();
            frame.setOnClickListener(view -> {
                if (bound != host.generation()) return;
                if (pile) {
                    host.openSet(set);
                    return;
                }
                if (!features.waitsForTap(picture)) {
                    host.open(next);
                    return;
                }
                features.loadNow(next);
                features.preview(picture, next, edge, features.mediaStamp(next));
                frame.setContentDescription(who + after);
            });
            hold(next, bound);
            frame.setFocusable(true);
        }

        /** The pill over the picture, which opens the list of who reacted. */
        private String bindReactions(NativeInbox.Message next, String counts) {
            if (reactions == null) {
                if (counts == null) return "";
                reactions = new TextView(context);
                pill = new GradientDrawable();
                pill.setCornerRadius(dp(11));
                reactions.setBackground(pill);
                reactions.setTextSize(12);
                reactions.setTextColor(host.palette().ink);
                reactions.setMaxLines(1);
                reactions.setPadding(dp(8), dp(2), dp(8), dp(2));
                FrameLayout.LayoutParams low = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.START);
                low.bottomMargin = dp(4);
                low.setMarginStart(dp(4));
                frame.addView(reactions, low);
            }
            reactions.setVisibility(counts == null ? View.GONE : View.VISIBLE);
            reactions.setText(counts == null ? "" : counts);
            boolean chose = counts != null && next.myReaction != null;
            pill.setColor(chose ? host.palette().chip : host.palette().background);
            pill.setStroke(dp(1), chose ? host.palette().linkStrong : host.palette().divider);
            String told = counts == null ? "" : "Reactions: " + counts
                    + (next.myReaction == null ? "" : ". You reacted " + next.myReaction);
            reactions.setContentDescription(counts == null ? null : told + ". Show who reacted");
            long bound = host.generation();
            reactions.setOnClickListener(counts == null ? null : view -> {
                if (bound == host.generation()) host.features().showReactions(next);
            });
            reactions.setOnLongClickListener(counts == null ? null : view -> {
                if (bound != host.generation()) return false;
                host.actions(next);
                return true;
            });
            reactions.setClickable(counts != null);
            reactions.setLongClickable(counts != null);
            reactions.setFocusable(counts != null);
            return told.isEmpty() ? "" : ". " + told;
        }
    }

    private static boolean video(NativeInbox.Message message) { return message.kind == NativeInbox.KIND_VIDEO; }

    /** "7 photos", in what they are. */
    static String counted(List<NativeInbox.Message> set) {
        int videos = 0;
        for (NativeInbox.Message one : set) if (video(one)) videos++;
        return set.size() + (videos == 0 ? " photos" : videos == set.size() ? " videos" : " photos and videos");
    }

    /**
     * The cards. A short, distinctly horizontal drag on one of them replies to that message and moves all of
     * them, as in Messenger; everything else is Android's own.
     */
    private final class Strip extends FrameLayout {
        private Tile target;
        private long page, opened;
        private final ReplySwipe swipe = new ReplySwipe(this, density, this::setTranslationX);

        Strip() { super(context); }

        void reset() {
            swipe.reset();
            target = null;
        }

        @Override public boolean dispatchTouchEvent(MotionEvent event) {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                reset();
                float x = event.getX(), y = event.getY();
                // The first lies over the next. A pile answers as its front, wherever it is touched.
                for (Tile tile : tiles) {
                    View frame = tile.frame;
                    if (tile.message == null || !pile && (x < frame.getLeft() || x >= frame.getRight()
                            || y < frame.getTop() || y >= frame.getBottom())) {
                        continue;
                    }
                    opened = host.replyGeneration(tile.message);
                    if (opened < 0) break;
                    target = tile;
                    page = host.generation();
                    swipe.arm(event, own);
                    break;
                }
                return super.dispatchTouchEvent(event);
            }
            NativeInbox.Message message = target == null ? null : target.message;
            switch (swipe.turn(event, page == host.generation())) {
                case CLAIM:
                    MotionEvent cancel = MotionEvent.obtain(event);
                    cancel.setAction(MotionEvent.ACTION_CANCEL);
                    try { super.dispatchTouchEvent(cancel); } finally { cancel.recycle(); }
                    return true;
                case REPLY:
                    if (message != null && host.replyGeneration(message) == opened) host.reply(message);
                    return true;
                case DRAG: case END: return true;
                default: return super.dispatchTouchEvent(event);
            }
        }
    }

    private final Context context;
    private final float density;
    private final Host host;
    final LinearLayout container;
    private final TextView date, identity, face;
    private TextView words;
    private final GradientDrawable circle = new GradientDrawable();
    private final Strip strip;
    /** The first is the front one. */
    private final Tile[] tiles = new Tile[PhotoRuns.PILE];
    private List<NativeInbox.Message> set = Collections.emptyList();
    private List<NativeSendFlow.Waiting> going = Collections.emptyList();
    private LinearLayout readers;
    private TextView moreReaders;
    private final List<TextView> faces = new ArrayList<>();
    private boolean own, pile;

    PhotoGridRow(Context context, float density, Host host) {
        this.context = context;
        this.density = density;
        this.host = host;
        container = new LinearLayout(context);
        container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
        container.setOrientation(LinearLayout.VERTICAL);
        container.setClipToPadding(false);
        date = new TextView(context);
        date.setGravity(Gravity.CENTER);
        date.setTextSize(12);
        container.addView(date, new LinearLayout.LayoutParams(-1, -2));
        identity = new TextView(context);
        identity.setTextSize(12);
        identity.setPadding(dp(12), dp(4), dp(12), dp(4));
        identity.setMaxLines(2);
        container.addView(identity, new LinearLayout.LayoutParams(-1, -2));
        strip = new Strip();
        // The cards of a pile are turned, and reach past their own square.
        strip.setClipChildren(false);
        for (int i = tiles.length - 1; i >= 0; i--) {
            tiles[i] = new Tile();
            strip.addView(tiles[i].frame, new FrameLayout.LayoutParams(0, 0, Gravity.TOP | Gravity.START));
        }
        container.addView(strip, new LinearLayout.LayoutParams(-2, -2));
        face = new TextView(context);
        circle.setCornerRadius(dp(PICTURE_DP / 2));
        face.setGravity(Gravity.CENTER);
        face.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 13);
        face.setTextColor(Color.WHITE);
        face.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        face.setIncludeFontPadding(false);
        face.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        face.setVisibility(View.GONE);
        LinearLayout.LayoutParams gutter = new LinearLayout.LayoutParams(dp(PICTURE_DP), dp(PICTURE_DP));
        gutter.topMargin = -dp(PICTURE_DP);
        gutter.setMarginStart(-dp(GUTTER_DP));
        container.addView(face, gutter);
        container.setTag(this);
    }

    /** What a card shows: a saved message, or one on its way. */
    private static Object at(List<NativeInbox.Message> saved, List<NativeSendFlow.Waiting> going, int place) {
        // Both lists are in the order the pictures were picked. One that failed for a while can come in late.
        int one = 0, other = 0;
        for (;; place--) {
            boolean first = other == going.size() || one < saved.size() && saved.get(one).setIndex <= going.get(other).setIndex;
            Object now = first ? saved.get(one++) : going.get(other++);
            if (place == 0) return now;
        }
    }

    /**
     * @param next  the saved pictures in the order they were picked
     * @param going those still on their way
     */
    void bind(List<NativeInbox.Message> next, List<NativeSendFlow.Waiting> going, Info info) {
        this.going = going;
        int count = next.size() + going.size();
        strip.reset();
        strip.setTranslationX(0);
        set = next;
        own = info.own;
        pile = count > PhotoRuns.SPREAD;
        container.setBackgroundColor(host.ground());
        date.setTextColor(host.words(host.palette().subtle));
        identity.setTextColor(host.words(host.palette().muted));
        if (moreReaders != null) moreReaders.setTextColor(host.words(host.palette().muted));
        container.setGravity(own ? Gravity.END : Gravity.START);
        container.setPaddingRelative(info.side, dp(6), info.end, dp(8));
        date.setPaddingRelative(Math.max(0, info.end - info.side), dp(8), Math.max(0, info.side - info.end), dp(8));
        date.setVisibility(info.date == null ? View.GONE : View.VISIBLE);
        date.setText(info.date == null ? "" : info.date);
        identity.setVisibility(info.name == null ? View.GONE : View.VISIBLE);
        identity.setText(info.name == null ? "" : info.name);
        identity.setTextAlignment(own ? View.TEXT_ALIGNMENT_VIEW_END : View.TEXT_ALIGNMENT_VIEW_START);
        int edge = dp(CARD_DP);
        for (int i = 0; i < tiles.length; i++) {
            Tile tile = tiles[i];
            if (i >= count) {
                tile.empty();
                continue;
            }
            FrameLayout.LayoutParams at = (FrameLayout.LayoutParams) tile.frame.getLayoutParams();
            at.width = at.height = edge;
            if (pile) {
                at.topMargin = dp(PILE_TOP_DP);
                at.setMarginStart(dp(PILE_SIDE_DP));
                at.setMarginEnd(dp(PILE_SIDE_DP));
            } else {
                // The last one is at the edge its sender's messages keep to.
                boolean aside = (count - 1 - i) % 2 == 1;
                at.topMargin = dp(STEP_DP) * i;
                at.setMarginStart(own != aside ? dp(ASIDE_DP) : 0);
                at.setMarginEnd(0);
            }
            tile.frame.setLayoutParams(at);
            tile.frame.setTranslationX(pile ? dp(LIES[i][0]) : 0);
            tile.frame.setTranslationY(pile ? dp(LIES[i][1]) : 0);
            tile.frame.setRotation(pile ? LIES[i][2] : 0);
            Object card = at(set, going, i);
            String which = pile ? going.isEmpty() ? counted(set) : count + " photos"
                    : (card instanceof NativeInbox.Message ? video((NativeInbox.Message) card)
                            : ((NativeSendFlow.Waiting) card).thing == NativeSendFlow.Thing.VIDEO) ? "Video " + (i + 1) + " of " + count
                    : "Photo " + (i + 1) + " of " + count;
            if (card instanceof NativeSendFlow.Waiting) {
                NativeSendFlow.Waiting row = (NativeSendFlow.Waiting) card;
                tile.go(row, pile ? going.get(going.size() - 1) : row, which, !pile || i == 0);
            } else if (pile && i > 0) tile.behind((NativeInbox.Message) card, set, edge);
            else tile.show((NativeInbox.Message) card, info, which, pile, edge);
        }
        written(info.words);
        if (info.face == null) {
            face.setVisibility(View.GONE);
            host.face(face, null);
        } else {
            face.setBackground(circle);
            face.setVisibility(View.VISIBLE);
            host.face(face, info.face);
        }
        bindReaders();
        paint();
    }

    /** The bubble under the pictures, as the message will have it once it is sent. */
    private void written(String said) {
        if (words == null) {
            if (said.isEmpty()) return;
            words = new TextView(context);
            words.setTextSize(16);
            words.setPadding(dp(12), dp(8), dp(12), dp(8));
            GradientDrawable bubble = new GradientDrawable();
            bubble.setCornerRadius(dp(CORNER_DP));
            words.setBackground(bubble);
            container.addView(words, container.indexOfChild(strip) + 1, new LinearLayout.LayoutParams(-2, -2));
        }
        words.setVisibility(said.isEmpty() ? View.GONE : View.VISIBLE);
        words.setText(said);
        ((GradientDrawable) words.getBackground()).setColor(host.accent());
        words.setTextColor(host.ink());
    }

    /** Lights the one picture that was jumped to, or the front of the pile it is in. */
    void paint() {
        for (Tile tile : tiles) {
            float level = tile.message == null ? -1 : host.lit(tile.message.id);
            if (pile) {
                level = -1;
                if (tile == tiles[0]) for (NativeInbox.Message one : set) level = Math.max(level, host.lit(one.id));
            }
            if (level < 0) {
                tile.frame.setForeground(null);
                continue;
            }
            GradientDrawable light = new GradientDrawable();
            light.setColor((host.palette().selection & 0xffffff) | (int) (160 * level) << 24);
            tile.frame.setForeground(light);
        }
    }

    /** What a long press lifts for this message, or null when no tile here is it. */
    List<View> parts(String id) {
        for (int i = 0; i < set.size(); i++) {
            // A pile is lifted as it lies.
            if (!set.get(i).id.equals(id)) continue;
            if (pile) return Collections.singletonList(strip);
            for (Tile tile : tiles) if (tile.message == set.get(i)) return Collections.singletonList(tile.frame);
        }
        return null;
    }

    /** Who read up to one of these messages, under them. */
    private void bindReaders() {
        List<String[]> who = new ArrayList<>();
        int beyond = 0;
        for (NativeInbox.Message message : set) {
            if (message.readers == null) continue;
            for (int i = 0; i + 1 < message.readers.length; i += 2) {
                who.add(new String[] {message.readers[i], message.readers[i + 1], message.threadId});
            }
            beyond += message.moreReaders;
        }
        if (readers == null) {
            if (who.isEmpty()) return;
            readers = new LinearLayout(context);
            readers.setGravity(Gravity.CENTER_VERTICAL);
            moreReaders = new TextView(context);
            // "+4" also on a right-to-left screen.
            moreReaders.setTextDirection(View.TEXT_DIRECTION_LTR);
            moreReaders.setTextSize(11);
            moreReaders.setTextColor(host.words(host.palette().muted));
            moreReaders.setPaddingRelative(dp(4), 0, 0, 0);
            moreReaders.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            readers.addView(moreReaders, new LinearLayout.LayoutParams(-2, -2));
            LinearLayout.LayoutParams under = new LinearLayout.LayoutParams(-2, -2);
            under.topMargin = dp(2);
            under.gravity = Gravity.END;
            container.addView(readers, under);
        }
        readers.setVisibility(who.isEmpty() ? View.GONE : View.VISIBLE);
        // Where it is under every other row: a picture must not step aside on its way down.
        LinearLayout.LayoutParams end = (LinearLayout.LayoutParams) readers.getLayoutParams();
        int margin = dp(READER_END_DP) - container.getPaddingEnd();
        if (end.getMarginEnd() != margin) {
            end.setMarginEnd(margin);
            readers.setLayoutParams(end);
        }
        while (faces.size() < who.size()) {
            TextView reader = new TextView(context);
            reader.setGravity(Gravity.CENTER);
            reader.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 8);
            reader.setTextColor(Color.WHITE);
            reader.setIncludeFontPadding(false);
            reader.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(dp(READER_DP), dp(READER_DP));
            place.setMarginStart(dp(2));
            readers.addView(reader, faces.size(), place);
            faces.add(reader);
        }
        for (int i = 0; i < faces.size(); i++) {
            TextView reader = faces.get(i);
            if (i >= who.size()) {
                if (reader.getVisibility() == View.GONE) continue;
                reader.setVisibility(View.GONE);
                host.reader(reader, null, null, null);
                continue;
            }
            reader.setVisibility(View.VISIBLE);
            host.reader(reader, who.get(i)[0], who.get(i)[1], who.get(i)[2]);
        }
        moreReaders.setVisibility(beyond > 0 ? View.VISIBLE : View.GONE);
        moreReaders.setText(beyond > 0 ? "+" + beyond : "");
    }

    private int dp(int value) { return Math.round(value * density); }
}
