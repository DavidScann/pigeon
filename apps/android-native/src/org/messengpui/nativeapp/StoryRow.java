package org.messengpui.nativeapp;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * The row above the chats: each picture with its note over it, a ring for a story and a dot for who is active. A note
 * with a song and words has the song over the picture and the words on its lower edge.
 */
final class StoryRow {
    private static final String TALL = "row_tall";
    /** Implementation choice: how long the place is held when nothing comes, as without a connection. */
    private static final long WAIT_MS = 15_000;

    final HorizontalScrollView view;
    private final LinearLayout people;
    private final Context context;
    private final Palette palette;
    private final float density;
    private final Consumer<Stories.Person> open, note;
    private final BiConsumer<TextView, String> picture;
    private List<Object> shown = new ArrayList<>();
    /** How tall the row was the last time, so that it does not push the chats down as it comes. */
    private final int before;
    private boolean waited;

    StoryRow(Context context, Palette palette, float density, Consumer<Stories.Person> open, Consumer<Stories.Person> note,
            BiConsumer<TextView, String> picture) {
        this.context = context;
        this.palette = palette;
        this.density = density;
        this.open = open;
        this.note = note;
        this.picture = picture;
        view = new HorizontalScrollView(context);
        view.setHorizontalScrollBarEnabled(false);
        people = new LinearLayout(context);
        people.setPadding(dp(8), dp(4), dp(8), dp(4));
        view.addView(people);
        view.setVisibility(View.GONE);
        before = context.getSharedPreferences("stories", Context.MODE_PRIVATE).getInt(TALL, 0);
        view.postDelayed(() -> {
            waited = true;
            if (shown.isEmpty()) view.setVisibility(View.GONE);
        }, WAIT_MS);
    }

    private int dp(int n) { return Math.round(density * n); }

    /** {@code coming} while more of it is on its way. */
    void show(List<Stories.Person> row, boolean coming) {
        boolean held = coming && !waited && before > 0;
        people.setMinimumHeight(held ? before : 0);
        if (row.isEmpty() && held) {
            if (people.getChildCount() == 0) for (int i = 0; i < 5; i++) people.addView(blank(), new LinearLayout.LayoutParams(dp(88), before - dp(8)));
            view.setVisibility(View.VISIBLE);
            return;
        }
        List<Object> now = new ArrayList<>();
        boolean notes = false, both = false;
        for (Stories.Person person : row) {
            now.add(Stories.look(person));
            notes |= person.own || !person.note().isEmpty();
            both |= both(person);
        }
        view.setVisibility(row.isEmpty() ? View.GONE : View.VISIBLE);
        if (!coming && !row.isEmpty()) people.post(this::remember);
        if (now.equals(shown)) return;
        shown = now;
        people.removeAllViews();
        for (Stories.Person person : row) people.addView(one(person, notes, both ? 8 : 0), new LinearLayout.LayoutParams(dp(88), -2));
    }

    private void remember() {
        int tall = 0;
        for (int i = 0; i < people.getChildCount(); i++) tall = Math.max(tall, people.getChildAt(i).getHeight());
        if (tall == 0) return;
        tall += people.getPaddingTop() + people.getPaddingBottom();
        SharedPreferences kept = context.getSharedPreferences("stories", Context.MODE_PRIVATE);
        if (kept.getInt(TALL, 0) != tall) kept.edit().putInt(TALL, tall).apply();
    }

    /** Where a picture will be. */
    private View blank() {
        FrameLayout column = new FrameLayout(context);
        View circle = new View(context);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(28));
        ground.setColor(palette.surface);
        circle.setBackground(ground);
        FrameLayout.LayoutParams middle = new FrameLayout.LayoutParams(dp(56), dp(56), Gravity.CENTER);
        column.addView(circle, middle);
        return column;
    }

    private TextView line(String words, int color, int most) {
        TextView line = ScreenParts.text(context, words, 12, color);
        ScreenParts.inCenter(line);
        line.setMaxLines(most);
        line.setEllipsize(TextUtils.TruncateAt.END);
        return line;
    }

    private static boolean both(Stories.Person person) { return !person.note().isEmpty() && person.noteCard().both(); }

    private LinearLayout bubble(TextView... lines) {
        LinearLayout bubble = new LinearLayout(context);
        bubble.setOrientation(LinearLayout.VERTICAL);
        bubble.setGravity(Gravity.CENTER_HORIZONTAL);
        for (TextView line : lines) bubble.addView(line);
        bubble.setPadding(dp(8), dp(4), dp(8), dp(4));
        GradientDrawable paper = new GradientDrawable();
        paper.setCornerRadius(dp(12));
        paper.setColor(palette.dark ? palette.surface : palette.background);
        paper.setStroke(Math.max(1, dp(1)), palette.divider);
        bubble.setBackground(paper);
        bubble.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        return bubble;
    }

    /** {@code room} is kept under every picture, so that the names stay on one line, for words on the edge of one. */
    private View one(Stories.Person person, boolean notes, int room) {
        String name = person.own ? "Your note" : person.name;
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setGravity(Gravity.CENTER_HORIZONTAL);
        column.setPadding(dp(4), dp(4), dp(4), dp(4));
        column.setFocusable(true);
        ScreenParts.touchable(column);

        FrameLayout top = new FrameLayout(context);
        boolean ring = person.ring();
        if (ring) {
            View circle = new View(context);
            GradientDrawable line = new GradientDrawable();
            line.setCornerRadius(dp(32));
            line.setStroke(dp(2), person.unseenStory() ? palette.dot : palette.divider);
            circle.setBackground(line);
            FrameLayout.LayoutParams around = new FrameLayout.LayoutParams(dp(64), dp(64), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
            around.bottomMargin = dp(room);
            top.addView(circle, around);
        }
        TextView avatar = new TextView(context);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(28));
        ground.setColor(NativeInboxAdapter.avatarColor(person.id));
        avatar.setBackground(ground);
        avatar.setGravity(Gravity.CENTER);
        avatar.setTextSize(22);
        avatar.setTextColor(Color.WHITE);
        avatar.setText(NativeInboxAdapter.initial(person.name));
        avatar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        boolean rtl = column.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL;
        Drawable active = person.minutes == 0 ? new PresenceDot(palette.background, density, rtl)
                : person.minutes > 0 ? new AgoBadge(person.minutes, palette.background, density, rtl) : null;
        boolean both = both(person);
        if (!both) avatar.setForeground(active);
        picture.accept(avatar, person.face());
        FrameLayout.LayoutParams middle = new FrameLayout.LayoutParams(dp(56), dp(56), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        middle.bottomMargin = dp(4 + room);
        top.addView(avatar, middle);
        if (both && active != null) {
            // Raised, clear of the words.
            View badge = new View(context);
            badge.setForeground(active);
            FrameLayout.LayoutParams raised = new FrameLayout.LayoutParams(dp(56), dp(56), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
            raised.bottomMargin = dp(room + 16);
            top.addView(badge, raised);
        }
        String words = person.note();
        boolean none = words.isEmpty();
        if (!none || person.own) {
            Stories.Card card = none ? null : person.noteCard();
            LinearLayout over = none ? bubble(line("Share a note…", palette.muted, 2))
                    : card.title.isEmpty() ? bubble(line(card.text, palette.ink, 2))
                    : card.artist.isEmpty() ? bubble(line("♪ " + card.title, palette.ink, 1))
                    : bubble(line("♪ " + card.title, palette.ink, 1), line(card.artist, palette.muted, 1));
            top.addView(over, new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.CENTER_HORIZONTAL));
            if (both) {
                LinearLayout below = bubble(line(card.text, palette.ink, 1));
                below.setOnClickListener(tapped -> note.accept(person));
                top.addView(below, new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL));
            }
            // The whole strip over the picture takes the tap: the bubble alone is thinner than a finger.
            View strip = new View(context) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            strip.setFocusable(true);
            strip.setContentDescription(none ? "Share a note…" : name + ", note: " + words);
            strip.setOnClickListener(tapped -> note.accept(person));
            top.addView(strip, new FrameLayout.LayoutParams(-1, dp(48), Gravity.TOP));
        }
        // Everyone sits on one line, with room for a note over them only while somebody has one.
        column.addView(top, new LinearLayout.LayoutParams(-1, dp((notes ? 92 : 64) + room)));

        TextView label = ScreenParts.text(context, name, 12, palette.ink);
        ScreenParts.inCenter(label);
        label.setSingleLine(true);
        label.setEllipsize(TextUtils.TruncateAt.END);
        label.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        column.addView(label, new LinearLayout.LayoutParams(-1, -2));
        column.setContentDescription(person.own ? "Your story" : name + Presence.spoken(person.minutes)
                + (person.hasStory() ? person.unseenStory() ? ", unread story" : ", story" : ""));
        column.setOnClickListener(tapped -> open.accept(person));
        return column;
    }
}
