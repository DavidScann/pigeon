package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.text.DateFormat;
import java.util.Collections;
import java.util.Date;
import java.util.List;
import java.util.Objects;
import java.util.function.Consumer;

import static org.messengpui.nativeapp.NativeInboxController.Screen;
import org.messengpui.nativeapp.NativeInboxCompose.Pending;
import org.messengpui.nativeapp.NativeInboxCompose.Reply;
import org.messengpui.nativeapp.NativeInboxController.HistoryPosition;

/** Displays immutable inbox snapshots. List positions never stand in for opaque IDs. */
final class NativeInboxAdapter extends BaseAdapter {
    private static final long GROUP_GAP_MS = 5 * 60 * 1000;
    private static final long TIME_GAP_MS = 15 * 60 * 1000;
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
    private boolean quoted;
    private boolean webThreads;
    private long generation;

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
        if (this.screen == screen && messages == next && pending == unsent && this.quoted == quoted
                && Objects.equals(this.anchor, anchor)) return;
        this.quoted = quoted;
        this.screen = screen;
        this.anchor = anchor;
        messages = next;
        pending = unsent;
        generation++;
        notifyDataSetChanged();
    }

    List<Pending> pending() { return pending; }

    /** Thread rows are web-session metadata: saved name, encryption state and last activity. */
    void showWebThreads() { webThreads = true; }

    // Keep thread heads and search results newest first. History is read from top
    // to bottom. Reverse only the address calculation, never the immutable pages.
    int receivedIndex(int position) {
        return screen == Screen.HISTORY ? messages.size() - 1 - position : position;
    }

    int receivedPosition(int index) {
        return screen == Screen.HISTORY ? messages.size() - 1 - index : index;
    }

    HistoryPosition capture(int index, int top) {
        if (index < 0 || index >= getCount()) return null;
        int received = receivedIndex(index);
        String id = received < 0 ? pending.get(-1 - received).clientId : null;
        return new HistoryPosition(id, Math.max(0, received), top);
    }

    int locate(HistoryPosition saved) {
        if (saved == null) return -1;
        if (saved.clientId == null) return receivedPosition(saved.receivedIndex);
        for (int i = 0; i < pending.size(); i++) {
            if (saved.clientId.equals(pending.get(i).clientId)) return messages.size() + i;
        }
        return -1;
    }

    @Override public int getCount() { return messages.size() + pending.size(); }
    @Override public Object getItem(int position) {
        return position < messages.size() ? messages.get(receivedIndex(position))
                : pending.get(position - messages.size());
    }
    @Override public int getViewTypeCount() { return 3; }
    @Override public int getItemViewType(int position) {
        return position >= messages.size() ? 1 : screen == Screen.HISTORY ? 2 : 0;
    }
    @Override public long getItemId(int position) { return position; }

    @Override public View getView(int position, View recycled, ViewGroup parent) {
        if (position >= messages.size()) {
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
        NativeInbox.Message message = messages.get(receivedIndex(position));
        if (screen == Screen.HISTORY) {
            HistoryRow row = recycled != null && recycled.getTag() instanceof HistoryRow
                    ? (HistoryRow) recycled.getTag() : new HistoryRow();
            NativeInbox.Message previous = position == 0 ? null : messages.get(receivedIndex(position - 1));
            row.bind(message, previous, message.id.equals(anchor));
            return row.container;
        }
        Row row = recycled != null && recycled.getTag() instanceof Row
                ? (Row) recycled.getTag() : new Row();
        if (webThreads && screen == Screen.THREADS) {
            String title = NativeWebInbox.title(message);
            String when = message.timestampMs > 0 ? time.format(new Date(message.timestampMs)) : null;
            String subtitle = NativeWebInbox.subtitle(message, when);
            boolean unreadThread = message.unread > 0;
            row.identity.setText(unreadThread ? "●  " + title : title);
            row.identity.setTextColor(unreadThread ? Color.rgb(0, 78, 184) : Color.rgb(17, 17, 17));
            row.body.setTypeface(unreadThread ? row.bold : row.normal);
            row.body.setText(subtitle);
            row.body.setTextColor(!NativeWebInbox.readable(message) ? Color.rgb(166, 43, 57) : Color.rgb(71, 74, 79));
            row.container.setContentDescription((!NativeWebInbox.readable(message) ? "Encrypted conversation " : message.encrypted
                    ? "End-to-end encrypted conversation " : "Open conversation ")
                    + title + ". " + subtitle);
            long bound = generation;
            row.container.setOnClickListener(view -> {
                if (bound == generation) open.accept(message);
            });
            row.container.setOnLongClickListener(null);
            row.container.setLongClickable(false);
            return row.container;
        }
        boolean result = screen == Screen.SEARCH;
        NativeInbox.Preview local = screen == Screen.THREADS ? message.preview : null;
        boolean showLocal = local != null && (local.draft || local.pendingCount > 0);
        String displayed = showLocal ? localText(local) : message.display();
        String identity = message.threadId;
        if (result && !message.threadId.equals(message.senderId)) identity += " · " + message.sender();
        boolean unread = !result && message.activity.read == NativeInbox.Activity.UNREAD;
        row.identity.setText(unread ? "●  " + identity : identity);
        row.identity.setTextColor(unread ? Color.rgb(0, 78, 184) : Color.rgb(17, 17, 17));
        row.body.setTypeface(unread ? row.bold : row.normal);
        row.body.setText(displayed);
        row.body.setTextColor(!showLocal ? Color.rgb(71, 74, 79)
                : local.draft ? Color.rgb(166, 43, 57) : Color.rgb(0, 78, 184));
        row.container.setContentDescription((result ? "Open matching message in "
                : "Open local conversation ") + identity + (unread ? ". Unread. " : ". ") + displayed);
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

    private static String localText(NativeInbox.Preview local) {
        String label = local.draft ? "Draft" : "Unsent";
        if (local.pendingCount > 1 || local.draft && local.pendingCount == 1) {
            label = (local.draft ? "Draft · " : "") + local.pendingCount + " unsent";
        }
        return NativeInboxController.hasQueryText(local.excerpt) ? label + " · " + local.excerpt : label;
    }

    private final class HistoryRow {
        final LinearLayout container = new LinearLayout(context);
        final TextView date = new TextView(context);
        final TextView identity = new TextView(context);
        final TextView body = new TextView(context) {
            @Override public boolean onTouchEvent(MotionEvent event) {
                // Selectable text normally consumes the first click to acquire touch focus.
                // Take focus on release so scrolling and selection still belong to Android.
                if (event.getActionMasked() == MotionEvent.ACTION_UP && !hasFocus() && !hasSelection()) {
                    requestFocus();
                }
                return super.onTouchEvent(event);
            }
        };
        final GradientDrawable bubble = new GradientDrawable();
        final TextView edited = new TextView(context);
        final TextView reactions = new TextView(context);
        final TextView reaction = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };

        HistoryRow() {
            container.setLayoutParams(new AbsListView.LayoutParams(-1, -2));
            container.setOrientation(LinearLayout.VERTICAL);
            date.setGravity(Gravity.CENTER);
            date.setTextColor(Color.rgb(90, 94, 101));
            date.setTextSize(12);
            date.setPadding(0, dp(10), 0, dp(7));
            container.addView(date, new LinearLayout.LayoutParams(-1, -2));
            identity.setTextSize(13);
            identity.setPadding(dp(12), dp(6), dp(12), dp(3));
            identity.setMaxLines(2);
            identity.setEllipsize(TextUtils.TruncateAt.END);
            container.addView(identity, new LinearLayout.LayoutParams(-1, -2));
            bubble.setCornerRadius(dp(19));
            body.setBackground(bubble);
            body.setPadding(dp(14), dp(9), dp(14), dp(9));
            body.setTextSize(16);
            body.setTextColor(Color.rgb(16, 17, 20));
            body.setTextIsSelectable(true);
            body.setMaxWidth(dp(340));
            container.addView(body, new LinearLayout.LayoutParams(-2, -2));
            reaction.setTextSize(17);
            reaction.setTextColor(Color.rgb(0, 78, 184));
            reaction.setPadding(dp(12), dp(10), dp(12), dp(10));
            reaction.setFocusable(true);
            container.addView(reaction, new LinearLayout.LayoutParams(-2, -2));
            // After the local reaction, so the child positions of the existing views are unchanged.
            edited.setText("Edited");
            edited.setTextSize(12);
            edited.setTextColor(Color.rgb(90, 94, 101));
            edited.setPadding(dp(14), dp(2), dp(14), 0);
            container.addView(edited, new LinearLayout.LayoutParams(-2, -2));
            reactions.setTextSize(14);
            reactions.setTextColor(Color.rgb(71, 74, 79));
            reactions.setPadding(dp(14), dp(2), dp(14), 0);
            container.addView(reactions, new LinearLayout.LayoutParams(-2, -2));
            container.setTag(this);
        }

        void bind(NativeInbox.Message message, NativeInbox.Message previous, boolean selected) {
            long gap = previous == null ? Long.MAX_VALUE : message.timestampMs - previous.timestampMs;
            boolean stamp = gap >= TIME_GAP_MS;
            boolean start = selected || gap >= GROUP_GAP_MS || previous == null
                    || !previous.senderId.equals(message.senderId);
            date.setVisibility(stamp ? View.VISIBLE : View.GONE);
            date.setText(stamp ? time.format(new Date(message.timestampMs)) : "");
            // The explicit owner and an opaque sender are not interchangeable. Only
            // the separately managed local pending items are known to be outgoing.
            boolean showName = selected || start && !message.threadId.equals(message.senderId);
            identity.setVisibility(showName ? View.VISIBLE : View.GONE);
            identity.setText(!showName ? "" : selected ? (quoted ? "Original · " : "Match · ") + message.sender()
                    : message.sender());
            identity.setTextColor(selected ? Color.rgb(0, 78, 184) : Color.rgb(86, 89, 94));
            container.setBackgroundColor(selected ? Color.rgb(232, 242, 255) : Color.WHITE);
            container.setPadding(dp(14), dp(start ? 5 : 1), dp(14), dp(2));
            bubble.setColor(selected ? Color.rgb(201, 226, 255) : Color.rgb(239, 240, 242));
            String shown = message.display();
            body.setText(shown);
            // An unsent message is a notice, not text: quieter than the rest.
            body.setTextColor(message.unsent ? Color.rgb(90, 94, 101) : Color.rgb(16, 17, 20));
            body.setContentDescription(showName ? null : message.sender() + ". " + shown);
            boolean wasEdited = message.edited && !message.unsent;
            edited.setVisibility(wasEdited ? View.VISIBLE : View.GONE);
            // The store already omits them for an unsent message; do not rely on it here.
            String counts = message.unsent ? null : message.reactions;
            reactions.setVisibility(counts == null ? View.GONE : View.VISIBLE);
            reactions.setText(counts == null ? "" : counts);
            reactions.setContentDescription(counts == null ? null : "Reactions: " + counts);
            int emoji = message.activity.reaction;
            reaction.setVisibility(emoji == 0 ? View.GONE : View.VISIBLE);
            reaction.setText(NativeInboxActivity.symbol(emoji));
            reaction.setContentDescription(emoji == 0 ? null : "Your local reaction, "
                    + NativeInboxActivity.label(emoji) + ". Change reaction");
            long bound = generation;
            // Keep Android's own long press for text selection. A tap opens reactions.
            body.setOnClickListener(view -> {
                if (bound == generation && !body.hasSelection()) actions.accept(message);
            });
            reaction.setOnClickListener(emoji == 0 ? null : view -> {
                if (bound == generation) actions.accept(message);
            });
            reaction.setClickable(emoji != 0);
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
            container.setPadding(dp(48), dp(6), dp(14), 0);
            GradientDrawable reference = new GradientDrawable();
            reference.setColor(Color.rgb(239, 240, 242));
            reference.setCornerRadius(dp(16));
            quote.setBackground(reference);
            quote.setTextColor(Color.rgb(72, 76, 82));
            quote.setTextSize(14);
            quote.setMaxWidth(dp(310));
            quote.setMaxLines(3);
            quote.setEllipsize(TextUtils.TruncateAt.END);
            quote.setPadding(dp(14), dp(8), dp(14), dp(8));
            container.addView(quote, new LinearLayout.LayoutParams(-2, -2));
            GradientDrawable bubble = new GradientDrawable();
            bubble.setColor(Color.rgb(0, 91, 213));
            bubble.setCornerRadius(dp(19));
            body.setBackground(bubble);
            body.setTextColor(Color.WHITE);
            body.setTextSize(16);
            body.setMaxWidth(dp(340));
            body.setPadding(dp(14), dp(9), dp(14), dp(9));
            body.setTextIsSelectable(true);
            container.addView(body, new LinearLayout.LayoutParams(-2, -2));
            LinearLayout detail = new LinearLayout(context);
            detail.setGravity(Gravity.CENTER_VERTICAL | Gravity.END);
            TextView label = new TextView(context);
            label.setText("Unsent · On this device");
            label.setTextSize(13);
            label.setTextColor(Color.rgb(86, 89, 94));
            label.setGravity(Gravity.END);
            detail.addView(label, new LinearLayout.LayoutParams(0, -2, 1));
            discard.setText("Remove");
            discard.setTextColor(Color.rgb(0, 78, 184));
            discard.setTextSize(14);
            discard.setFocusable(true);
            discard.setPadding(dp(12), dp(15), dp(4), dp(15));
            detail.addView(discard);
            container.addView(detail, new LinearLayout.LayoutParams(-1, -2));
            container.setTag(this);
        }
    }

    private int dp(int value) { return Math.round(value * density); }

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
            identity.setTextColor(Color.rgb(17, 17, 17));
            identity.setTextSize(15);
            identity.setTypeface(bold);
            identity.setMaxLines(2);
            identity.setEllipsize(TextUtils.TruncateAt.END);
            body.setTextSize(15);
            body.setMaxLines(3);
            body.setEllipsize(TextUtils.TruncateAt.END);
            container.addView(identity, new LinearLayout.LayoutParams(-1, -2));
            container.addView(body, new LinearLayout.LayoutParams(-1, -2));
            container.setTag(this);
        }
    }
}
