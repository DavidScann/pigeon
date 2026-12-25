package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.io.File;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * The full-screen "New message" search. Server people are shown with initials only: their pictures are never
 * requested. People suggested before anything is typed, and saved chats, come from this device and show the
 * pictures saved on it. Names and queries are never logged or saved by this screen.
 *
 * <p>The same search also picks several people, for a new group or for adding to one.
 */
final class NewMessage implements NewMessageFlow.Port, NewMessageFlow.Screen {
    private static final String MORE = "More people";
    /** The reference app's own heading. */
    private static final String SUGGESTED = "Suggested";

    private final Activity activity;
    private final String account, path;
    private final Palette palette;
    private final Consumer<String> open;
    /** Paints a picture saved on this device; it never fetches one. */
    private final BiConsumer<TextView, String> pictures;
    /** Null unless a single chat is being started and a group can be started instead. */
    private final Runnable newGroup;
    /** Null unless several people are being picked. */
    private final Pick pick;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final NewMessageFlow flow;
    /** People, with headings as strings. */
    private final List<Object> rows = new ArrayList<>();
    private Button submit;
    private Dialog dialog;
    private AlertDialog question;
    private EditText query;
    private TextView status;
    private BaseAdapter adapter;
    private long searchedOn, createdOn;

    /** A search that picks several people. {@code chosen} closes the screen by running its argument. */
    static final class Pick {
        final String title, button;
        final int min;
        final Set<String> excluded;
        final BiConsumer<List<NewMessageFlow.Person>, Runnable> chosen;
        /** Someone picked before the screen opens, or null. */
        final NewMessageFlow.Person first;

        Pick(String title, String button, int min, Set<String> excluded,
                BiConsumer<List<NewMessageFlow.Person>, Runnable> chosen) {
            this(title, button, min, excluded, chosen, null);
        }

        Pick(String title, String button, int min, Set<String> excluded,
                BiConsumer<List<NewMessageFlow.Person>, Runnable> chosen, NewMessageFlow.Person first) {
            this.first = first;
            this.title = title;
            this.button = button;
            this.min = min;
            this.excluded = excluded;
            this.chosen = chosen;
        }
    }

    private NewMessage(Activity activity, String account, Consumer<String> open, Runnable newGroup, Pick pick,
            BiConsumer<TextView, String> pictures) {
        this.pictures = pictures;
        this.newGroup = newGroup;
        this.pick = pick;
        this.activity = activity;
        this.account = account;
        this.open = open;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
        this.palette = Palette.forUiMode(activity.getResources().getConfiguration().uiMode);
        this.flow = new NewMessageFlow(this, new NewMessageFlow.Timer() {
            public long now() { return SystemClock.elapsedRealtime(); }
            public void post(Runnable task, long delayMs) { main.postDelayed(task, delayMs); }
            public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, this, pick == null ? null : pick.excluded);
    }

    static Dialog show(Activity activity, String account, Consumer<String> open, Runnable newGroup,
            BiConsumer<TextView, String> pictures) {
        NewMessage screen = new NewMessage(activity, account, open, newGroup, null, pictures);
        screen.create();
        return screen.dialog;
    }

    static Dialog pick(Activity activity, String account, Pick pick, BiConsumer<TextView, String> pictures) {
        NewMessage screen = new NewMessage(activity, account, null, null, pick, pictures);
        screen.create();
        return screen.dialog;
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView text(String value, int size, int color) {
        TextView view = new TextView(activity);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return ScreenParts.fromStart(view);
    }

    private void create() {
        dialog = new Dialog(activity, palette.dark ? android.R.style.Theme_Material_NoActionBar
                : android.R.style.Theme_Material_Light_NoActionBar);
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setBackgroundColor(palette.background);

        LinearLayout header = new LinearLayout(activity);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView close = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        close.setText("✕");
        close.setTextSize(20);
        close.setTextColor(palette.link);
        close.setGravity(Gravity.CENTER);
        close.setContentDescription(pick == null ? "Close new message" : "Close " + pick.title);
        close.setFocusable(true);
        close.setOnClickListener(v -> dialog.dismiss());
        header.addView(close, new LinearLayout.LayoutParams(dp(56), dp(56)));
        TextView title = text(pick == null ? "New message" : pick.title, 21, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        header.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        column.addView(header);

        query = new EditText(activity);
        query.setSingleLine(true);
        query.setHint("Name");
        query.setContentDescription("Search people by name");
        query.setTextColor(palette.ink);
        query.setHintTextColor(palette.muted);
        query.setPadding(dp(16), dp(12), dp(16), dp(12));
        query.setSaveEnabled(false);
        query.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        query.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        query.setImeOptions(EditorInfo.IME_ACTION_DONE);
        query.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(64) });
        query.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable value) { flow.query(value.toString()); }
        });
        column.addView(query, new LinearLayout.LayoutParams(-1, -2));

        if (newGroup != null) {
            TextView group = new TextView(activity) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            group.setText("New group");
            group.setTextSize(16);
            group.setTextColor(palette.link);
            group.setGravity(Gravity.CENTER_VERTICAL);
            group.setPadding(dp(16), 0, dp(16), 0);
            group.setFocusable(true);
            group.setOnClickListener(v -> {
                dialog.dismiss();
                newGroup.run();
            });
            column.addView(group, new LinearLayout.LayoutParams(-1, dp(56)));
        }

        status = text("", 14, palette.muted);
        status.setPadding(dp(16), dp(8), dp(16), dp(8));
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        column.addView(status, new LinearLayout.LayoutParams(-1, -2));

        adapter = new BaseAdapter() {
            @Override public int getCount() { return rows.size(); }
            @Override public Object getItem(int i) { return rows.get(i); }
            @Override public long getItemId(int i) { return i; }
            @Override public int getViewTypeCount() { return 2; }
            @Override public int getItemViewType(int i) { return rows.get(i) instanceof String ? 1 : 0; }
            @Override public boolean areAllItemsEnabled() { return false; }
            @Override public boolean isEnabled(int i) { return !(rows.get(i) instanceof String); }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                Object item = rows.get(i);
                return item instanceof String ? heading((String) item, recycled)
                        : row((NewMessageFlow.Person) item, recycled);
            }
        };
        ListView list = new ListView(activity);
        list.setDivider(new ColorDrawable(palette.divider));
        list.setDividerHeight(1);
        list.setAdapter(adapter);
        list.setOnItemClickListener((parent, view, index, id) -> {
            // A row recycled since it was drawn must not pick someone else.
            if (index >= 0 && index < rows.size() && rows.get(index) instanceof NewMessageFlow.Person
                    && view.getTag() == rows.get(index))
                flow.pick((NewMessageFlow.Person) rows.get(index));
        });
        column.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        if (pick != null) {
            submit = new Button(activity);
            submit.setAllCaps(false);
            submit.setText(pick.button);
            submit.setMinHeight(dp(56));
            submit.setEnabled(false);
            submit.setOnClickListener(v -> {
                List<NewMessageFlow.Person> chosen = flow.chosen();
                if (usable() && chosen.size() >= pick.min) pick.chosen.accept(chosen, () -> dialog.dismiss());
            });
            column.addView(submit, new LinearLayout.LayoutParams(-1, -2));
        }

        dialog.setContentView(column);
        dialog.setOnDismissListener(d -> {
            flow.close();
            if (question != null) question.dismiss();
            worker.shutdownNow();
        });
        Window window = dialog.getWindow();
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
                | WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        FullScreen.apply(window, palette);
        window.setWindowAnimations(android.R.style.Animation_InputMethod);
        if (pick != null && pick.first != null) flow.pick(pick.first);
        flow.start();
        dialog.show();
        window.setLayout(-1, -1);
        query.requestFocus();
    }

    private View heading(String label, View recycled) {
        if (recycled instanceof TextView) {
            ((TextView) recycled).setText(label);
            return recycled;
        }
        TextView heading = text(label, 13, palette.muted);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        heading.setPadding(dp(16), dp(16), dp(16), dp(6));
        if (Build.VERSION.SDK_INT >= 28) heading.setAccessibilityHeading(true);
        return heading;
    }

    private View row(NewMessageFlow.Person person, View recycled) {
        LinearLayout row = recycled instanceof LinearLayout ? (LinearLayout) recycled : null;
        if (row == null) {
            row = new LinearLayout(activity);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(dp(16), dp(10), dp(16), dp(10));
            row.setMinimumHeight(dp(56));
            TextView circle = text("", 15, palette.ink);
            circle.setGravity(Gravity.CENTER);
            circle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            row.addView(circle, new LinearLayout.LayoutParams(dp(40), dp(40)));
            LinearLayout words = new LinearLayout(activity);
            words.setOrientation(LinearLayout.VERTICAL);
            words.setPaddingRelative(dp(12), 0, 0, 0);
            for (int size : new int[]{ 16, 13 }) {
                TextView line = text("", size, size == 16 ? palette.ink : palette.muted);
                line.setSingleLine(true);
                line.setEllipsize(TextUtils.TruncateAt.END);
                words.addView(line);
            }
            row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
            TextView mark = text("✓", 18, palette.link);
            mark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            row.addView(mark);
        }
        TextView circle = (TextView) row.getChildAt(0);
        // A recycled row may still carry someone else's picture.
        InitialDrawable.fill(circle, person.thread == null ? person.userId : person.thread, person.name);
        pictures.accept(circle, person.picture);
        LinearLayout words = (LinearLayout) row.getChildAt(1);
        ((TextView) words.getChildAt(0)).setText(person.name);
        TextView context = (TextView) words.getChildAt(1);
        context.setText(person.context);
        context.setVisibility(person.context.isEmpty() ? View.GONE : View.VISIBLE);
        // As known when the row is drawn: nobody is asked about from here.
        boolean active = ChatPresence.latest().active(person.userId, System.currentTimeMillis());
        circle.setForeground(active ? new PresenceDot(palette.background,
                activity.getResources().getDisplayMetrics().density,
                row.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL) : null);
        String spoken = person.name + (active ? Presence.SPOKEN : "")
                + (person.context.isEmpty() ? "" : ", " + person.context);
        boolean chosen = false;
        for (NewMessageFlow.Person other : flow.chosen()) chosen |= other.userId.equals(person.userId);
        row.getChildAt(2).setVisibility(chosen ? View.VISIBLE : View.GONE);
        if (pick != null) spoken += chosen ? ", selected" : ", not selected";
        row.setContentDescription(spoken);
        row.setTag(person);
        return row;
    }

    // NewMessageFlow.Screen

    @Override public void show(List<NewMessageFlow.Person> saved, List<NewMessageFlow.Person> more,
            List<NewMessageFlow.Person> suggested, String message, boolean busy) {
        rows.clear();
        if (pick != null && !saved.isEmpty()) rows.add("Selected");
        rows.addAll(saved);
        if (!suggested.isEmpty()) {
            rows.add(SUGGESTED);
            rows.addAll(suggested);
        }
        if (!more.isEmpty()) {
            rows.add(pick == null ? MORE : "People");
            rows.addAll(more);
        }
        if (submit != null) {
            int count = saved.size();
            submit.setEnabled(count >= pick.min);
            submit.setText(count == 0 ? pick.button : pick.button + " (" + count + ")");
        }
        adapter.notifyDataSetChanged();
        status.setText(message);
        status.setVisibility(message.isEmpty() ? View.GONE : View.VISIBLE);
        query.setEnabled(!busy);
    }

    @Override public void confirm(NewMessageFlow.Person person, Runnable yes, Runnable no) {
        if (!usable()) return;
        question = new ChatQuestion(activity)
                .setTitle("Start a chat with " + person.name + "?")
                .setMessage("This creates the chat on Messenger. No message is sent.")
                .setPositiveButton("Start chat", (d, which) -> yes.run())
                .setNegativeButton("Cancel", (d, which) -> no.run())
                .setOnCancelListener(d -> no.run())
                .show();
    }

    @Override public void open(String thread) {
        if (!usable()) return;
        // A chat found by typing a name counts as opened from a search. The typed text is not kept.
        if (query.getText().toString().trim().length() > 0) RecentSearches.add(activity, account, thread);
        dialog.dismiss();
        open.accept(thread);
    }

    private boolean usable() {
        return dialog.isShowing() && !activity.isFinishing() && !activity.isDestroyed()
                && !MessengerSyncState.signingOut;
    }

    // NewMessageFlow.Port

    private long handle() {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        return !MessengerSyncState.signingOut && account.equals(now.account) ? now.handle : 0;
    }

    @Override public boolean online() {
        return handle() != 0 && MessengerSyncState.get().canSend(NativeSendFlow.Kind.PLAIN);
    }

    @Override public boolean sendingAllowed() {
        return NativeSendSetting.allowed(NativeSendSetting.of(activity.getSharedPreferences(
                MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE)), account);
    }

    private <T> void background(java.util.concurrent.Callable<T> work, T fallback, Consumer<T> done) {
        try {
            worker.execute(() -> {
                T value;
                try {
                    value = work.call();
                } catch (InterruptedException closing) {
                    return;
                } catch (Exception | LinkageError unavailable) {
                    value = fallback;
                }
                T result = value;
                main.post(() -> { if (usable()) done.accept(result); });
            });
        } catch (RejectedExecutionException closing) {
            // The screen is gone.
        }
    }

    @Override public void savedChats(String text, Consumer<List<NewMessageFlow.Person>> done) {
        Future<NativeInbox.Page> read = NativeInbox.searchChats(path, account, text, null, 20);
        background(() -> {
            NativeInbox.Page page = read.get();
            List<NewMessageFlow.Person> people = new ArrayList<>();
            for (NativeInbox.Message chat : page.messages)
                people.add(new NewMessageFlow.Person(null, NativeWebInbox.title(chat), "", chat.threadId, chat.threadId));
            return people;
        }, Collections.<NewMessageFlow.Person>emptyList(), done);
    }

    @Override public void suggested(boolean groupMembers, Consumer<List<NewMessageFlow.Person>> done) {
        background(() -> NewMessageFlow.suggestions(NativeInbox.locked(
                        () -> NativePeople.suggestedNative(path, account, groupMembers, NewMessageFlow.SUGGESTED),
                        null, null)),
                Collections.<NewMessageFlow.Person>emptyList(), done);
    }

    @Override public long search(String text) {
        searchedOn = handle();
        if (searchedOn == 0) return 0;
        try { return NativePeople.searchNative(searchedOn, text); }
        catch (RuntimeException | LinkageError unavailable) { return 0; }
    }

    /** Request numbers restart with each session, so an answer is only read from the one that was asked. */
    @Override public String[] result(long search) {
        if (searchedOn == 0 || handle() != searchedOn) return new String[]{ "failed" };
        try { return NativePeople.resultNative(searchedOn, search); }
        catch (RuntimeException | LinkageError unavailable) { return new String[]{ "failed" }; }
    }

    @Override public void findChat(String userId, Consumer<String> done) {
        background(() -> NativePeople.findChatNative(path, account, userId), null, done);
    }

    @Override public long create(long search, String userId) {
        if (searchedOn == 0 || handle() != searchedOn) return 0;
        createdOn = searchedOn;
        try { return NativePeople.createNative(createdOn, search, userId); }
        catch (RuntimeException | LinkageError unavailable) { return 0; }
    }

    @Override public String createState(long create) {
        if (createdOn == 0 || handle() != createdOn) return "absent";
        try { return NativePeople.createStateNative(createdOn, create); }
        catch (RuntimeException | LinkageError unavailable) { return "absent"; }
    }
}
