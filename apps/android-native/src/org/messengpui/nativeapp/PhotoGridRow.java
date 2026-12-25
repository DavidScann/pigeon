package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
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
 * One line of a grid of pictures, as one row of the chat: up to three square tiles, each its own message with
 * its own tap, long press, swipe to reply, reactions, mark and words for TalkBack. The lines of one bubble sit
 * close together and only its outer ends are rounded. An implementation choice.
 */
final class PhotoGridRow {
    private static final int GAP_DP = 2, WIDTH_DP = 260, MIN_WIDTH_DP = 120, CORNER_DP = 14;
    private static final int PICTURE_DP = 28, GUTTER_DP = 36, READER_DP = 14, COLUMNS = 3;

    /** What the chat list lends a row. */
    interface Host {
        NativeInboxView.Features features();
        Palette palette();
        int accent();
        /** What the row lays behind itself. */
        default int ground() { return palette().background; }
        /** The color of words straight on the chat's ground, which a theme can change. */
        default int words(int usual) { return usual; }
        /** Counts the rows submitted: a press on a row bound before the last one does nothing. */
        long generation();
        void open(NativeInbox.Message message);
        void actions(NativeInbox.Message message);
        /** Below 0 when the message takes no reply now. */
        long replyGeneration(NativeInbox.Message message);
        void reply(NativeInbox.Message message);
        /** The state mark a message carries, or null. */
        Integer mark(String id);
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
        private TextView more;
        private TextView pinned;
        private TextView reactions;
        private StateMark mark;
        private GradientDrawable pill;
        NativeInbox.Message message;

        Tile() {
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

        /** Over the picture and under the pills. */
        private void more(int hidden) {
            if (more == null) {
                if (hidden == 0) return;
                more = new TextView(context);
                // "+4" also on a right-to-left screen.
                more.setTextDirection(View.TEXT_DIRECTION_LTR);
                more.setGravity(Gravity.CENTER);
                more.setTextSize(22);
                more.setTextColor(Color.WHITE);
                more.setBackgroundColor(0x99000000);
                more.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                frame.addView(more, frame.indexOfChild(picture) + 1, new FrameLayout.LayoutParams(-1, -1));
            }
            more.setVisibility(hidden > 0 ? View.VISIBLE : View.GONE);
            more.setText(hidden > 0 ? "+" + (hidden + 1) : "");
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
                pinned.setPadding(dp(5), dp(1), dp(5), dp(1));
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

        /** Nothing is shown here: no late picture may land, and no press reaches a message. */
        void empty(int visibility) {
            message = null;
            picture.setTag(null);
            picture.setImageDrawable(null);
            picture.setForeground(null);
            frame.setForeground(null);
            frame.setTranslationX(0);
            frame.setContentDescription(null);
            frame.setOnClickListener(null);
            frame.setOnLongClickListener(null);
            frame.setClickable(false);
            frame.setLongClickable(false);
            frame.setFocusable(false);
            frame.setVisibility(visibility);
        }

        /** @param behind the pictures this tile also stands for, oldest first */
        void show(NativeInbox.Message next, Info info, int number, int of, List<NativeInbox.Message> behind,
                int edge) {
            int hidden = behind.size();
            message = next;
            frame.setVisibility(View.VISIBLE);
            frame.setTranslationX(0);
            boolean video = next.kind == NativeInbox.KIND_VIDEO;
            GradientDrawable ground = new GradientDrawable();
            ground.setColor(next.unsent ? host.palette().background : host.palette().surface);
            if (next.unsent) ground.setStroke(dp(1), host.palette().divider);
            frame.setBackground(ground);
            NativeInboxView.Features features = host.features();
            boolean shown = features.preview(picture, next, edge, next.unsent ? 0 : features.mediaStamp(next));
            if (!shown) {
                picture.setTag(null);
                picture.setImageDrawable(null);
                picture.setForeground(null);
            }
            picture.setVisibility(shown ? View.VISIBLE : View.GONE);
            String words = next.unsent ? next.unsentNotice(info.own) : video ? "🎥 Video" : "📷 Photo";
            label(shown ? null : words);
            more(hidden);
            boolean pin = next.pinned && !next.unsent;
            pinned(pin);
            String counts = next.unsent ? null : next.reactions;
            String told = bindReactions(next, counts);
            // The mark of the newest it stands for, so that nothing looks further along than it is known to be.
            NativeInbox.Message marked = next;
            for (NativeInbox.Message one : behind) if (host.mark(one.id) != null) marked = one;
            mark(host.mark(marked.id));
            String reached = !info.own || marked.unsent ? null
                    : NativeE2eeText.reached(marked.seenBy, marked.seen, marked.delivered);
            String which = (video ? "Video " : "Photo ") + number + " of " + of
                    + (info.said.isEmpty() ? "" : ". " + info.said);
            String after = (next.unsent ? ". " + words : "") + (pin ? ". Pinned" : "") + told
                    + (hidden > 0 ? ". " + hidden + " more not shown" : "") + (reached == null ? "" : ". " + reached);
            // Data saving may have left the picture for a tap. "+N" opens the rest at once, as ever.
            boolean waits = shown && hidden == 0 && features.waitsForTap(picture);
            frame.setContentDescription(which + (waits ? ". Tap to load" : "") + after);
            boolean alive = !next.unsent;
            long bound = host.generation();
            frame.setOnClickListener(!alive ? null : view -> {
                if (bound != host.generation()) return;
                if (hidden > 0 || !features.waitsForTap(picture)) {
                    host.open(next);
                    return;
                }
                features.loadNow(next);
                features.preview(picture, next, edge, features.mediaStamp(next));
                frame.setContentDescription(which + after);
            });
            frame.setOnLongClickListener(!alive ? null : view -> {
                if (bound != host.generation()) return false;
                host.actions(next);
                return true;
            });
            frame.setClickable(alive);
            frame.setLongClickable(alive);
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
                reactions.setPadding(dp(6), dp(2), dp(6), dp(2));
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

    /**
     * The tiles side by side. A short, distinctly horizontal drag on one of them replies to that message, as a
     * drag on a bubble does; everything else is Android's own.
     */
    private final class Strip extends LinearLayout {
        private Tile target;
        private long page, opened;
        private float startX, startY, direction;
        private boolean dragging;

        Strip() { super(context); }

        void reset() {
            if (dragging) slide(0);
            dragging = false;
            target = null;
        }

        private void slide(float offset) {
            // A tile on its way out is not cut at the strip's edge.
            setClipToOutline(offset == 0);
            target.frame.setTranslationX(offset);
        }

        @Override public boolean dispatchTouchEvent(MotionEvent event) {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                reset();
                startX = event.getX();
                startY = event.getY();
                for (Tile tile : tiles) {
                    View frame = tile.frame;
                    if (tile.message == null || tile.message.unsent || startX < frame.getLeft()
                            || startX >= frame.getRight() || startY < frame.getTop() || startY >= frame.getBottom()) {
                        continue;
                    }
                    opened = host.replyGeneration(tile.message);
                    if (opened < 0) break;
                    target = tile;
                    page = host.generation();
                    direction = own ? -1 : 1;
                    if (getLayoutDirection() == View.LAYOUT_DIRECTION_RTL) direction = -direction;
                    break;
                }
                return super.dispatchTouchEvent(event);
            }
            if (target == null) return super.dispatchTouchEvent(event);
            boolean consumed = dragging;
            if (page != host.generation() || action == MotionEvent.ACTION_CANCEL || event.getPointerCount() != 1
                    || !dragging && event.getEventTime() - event.getDownTime() > 320) {
                reset();
                return consumed || super.dispatchTouchEvent(event);
            }
            float distance = (event.getX() - startX) * direction;
            float vertical = Math.abs(event.getY() - startY);
            if (!dragging && action == MotionEvent.ACTION_MOVE) {
                if (distance < -dp(8) || vertical > dp(8) && distance < 2 * vertical) {
                    reset();
                } else if (distance >= dp(12) && distance >= 2 * vertical) {
                    MotionEvent cancel = MotionEvent.obtain(event);
                    cancel.setAction(MotionEvent.ACTION_CANCEL);
                    try { super.dispatchTouchEvent(cancel); } finally { cancel.recycle(); }
                    dragging = true;
                }
            }
            if (action == MotionEvent.ACTION_UP && target != null) {
                NativeInbox.Message message = target.message;
                boolean trigger = dragging && distance >= dp(56) && distance >= 2 * vertical
                        && host.replyGeneration(message) == opened;
                reset();
                if (trigger) host.reply(message);
                return consumed || super.dispatchTouchEvent(event);
            }
            if (!dragging) return super.dispatchTouchEvent(event);
            slide(direction * Math.max(0, Math.min(dp(72), distance)));
            return true;
        }
    }

    private final Context context;
    private final float density;
    private final Host host;
    final LinearLayout container;
    private final TextView date, identity, face;
    private final GradientDrawable circle = new GradientDrawable();
    private final Strip strip;
    private final Tile[] tiles = new Tile[COLUMNS];
    private LinearLayout readers;
    private TextView moreReaders;
    private final List<TextView> faces = new ArrayList<>();
    private boolean own;
    private boolean roundTop, roundBottom;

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
        identity.setTextSize(13);
        identity.setPadding(dp(12), dp(6), dp(12), dp(3));
        identity.setMaxLines(2);
        container.addView(identity, new LinearLayout.LayoutParams(-1, -2));
        strip = new Strip();
        for (int i = 0; i < COLUMNS; i++) {
            tiles[i] = new Tile();
            strip.addView(tiles[i].frame, new LinearLayout.LayoutParams(0, 0));
        }
        strip.setOutlineProvider(new ViewOutlineProvider() {
            @Override public void getOutline(View view, android.graphics.Outline outline) {
                int round = dp(CORNER_DP);
                // A rectangle that runs past a square end leaves that end unrounded.
                outline.setRoundRect(0, roundTop ? 0 : -round, view.getWidth(),
                        view.getHeight() + (roundBottom ? 0 : round), round);
            }
        });
        strip.setClipToOutline(true);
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

    /**
     * @param shown  the messages of the line's tiles, oldest first
     * @param hidden those behind the last tile
     */
    void bind(PhotoRuns.Line line, List<NativeInbox.Message> shown, List<NativeInbox.Message> hidden, Info info) {
        strip.reset();
        own = info.own;
        roundTop = line.top;
        roundBottom = line.bottom;
        container.setBackgroundColor(host.ground());
        date.setTextColor(host.words(host.palette().subtle));
        identity.setTextColor(host.words(host.palette().muted));
        if (moreReaders != null) moreReaders.setTextColor(host.words(host.palette().muted));
        container.setGravity(own ? Gravity.END : Gravity.START);
        boolean start = info.start && line.top;
        container.setPaddingRelative(info.side, dp(start ? 5 : 0), info.end, dp(2));
        date.setPaddingRelative(Math.max(0, info.end - info.side), dp(10), Math.max(0, info.side - info.end), dp(7));
        date.setVisibility(info.date == null ? View.GONE : View.VISIBLE);
        date.setText(info.date == null ? "" : info.date);
        identity.setVisibility(info.name == null ? View.GONE : View.VISIBLE);
        identity.setText(info.name == null ? "" : info.name);
        identity.setTextAlignment(own ? View.TEXT_ALIGNMENT_VIEW_END : View.TEXT_ALIGNMENT_VIEW_START);
        int screen = context.getResources().getDisplayMetrics().widthPixels;
        int width = Math.max(dp(MIN_WIDTH_DP), Math.min(dp(WIDTH_DP), screen * 7 / 10));
        int edge = (width - dp(GAP_DP) * (line.columns - 1)) / line.columns;
        int number = line.number, next = 0;
        for (int column = 0; column < COLUMNS; column++) {
            Tile tile = tiles[column];
            LinearLayout.LayoutParams size = (LinearLayout.LayoutParams) tile.frame.getLayoutParams();
            size.width = size.height = column < line.columns ? edge : 0;
            size.setMarginStart(column == 0 ? 0 : dp(GAP_DP));
            tile.frame.setLayoutParams(size);
            if (next < line.slots.length && line.slots[next] == column) {
                tile.show(shown.get(next), info, number++, line.of,
                        next == shown.size() - 1 ? hidden : Collections.emptyList(), edge);
                next++;
            } else {
                tile.empty(column < line.columns ? View.INVISIBLE : View.GONE);
            }
        }
        strip.invalidateOutline();
        if (info.face == null) {
            face.setVisibility(View.GONE);
            host.face(face, null);
        } else {
            face.setBackground(circle);
            face.setVisibility(View.VISIBLE);
            host.face(face, info.face);
        }
        bindReaders(shown, hidden);
        paint();
    }

    /** Lights the one picture that was jumped to. */
    void paint() {
        for (Tile tile : tiles) {
            float level = tile.message == null ? -1 : host.lit(tile.message.id);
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
        for (Tile tile : tiles) {
            if (tile.message != null && tile.message.id.equals(id)) {
                List<View> parts = new ArrayList<>();
                parts.add(tile.frame);
                return parts;
            }
        }
        return null;
    }

    /** Who read up to a message of this line, under it. */
    private void bindReaders(List<NativeInbox.Message> shown, List<NativeInbox.Message> hidden) {
        List<String[]> who = new ArrayList<>();
        int beyond = 0;
        for (List<NativeInbox.Message> part : java.util.Arrays.asList(shown, hidden)) {
            for (NativeInbox.Message message : part) {
                if (!own || message.unsent || message.readers == null) continue;
                for (int i = 0; i + 1 < message.readers.length; i += 2) {
                    who.add(new String[] {message.readers[i], message.readers[i + 1], message.threadId});
                }
                beyond += message.moreReaders;
            }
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
            moreReaders.setPaddingRelative(dp(3), 0, 0, 0);
            moreReaders.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            readers.addView(moreReaders, new LinearLayout.LayoutParams(-2, -2));
            LinearLayout.LayoutParams under = new LinearLayout.LayoutParams(-2, -2);
            under.topMargin = dp(2);
            container.addView(readers, under);
        }
        readers.setVisibility(who.isEmpty() ? View.GONE : View.VISIBLE);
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
