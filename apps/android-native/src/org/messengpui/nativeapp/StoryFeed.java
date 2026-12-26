package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.Consumer;

/**
 * "Notes and stories", an experiment that is off unless turned on: reads who has something up while the chat list
 * is in front, and shows it. Nothing is read or asked for while it is off. Main thread, but for its workers.
 */
final class StoryFeed {
    /** Implementation choice: how old the row may grow, and how soon a failure is tried again. */
    static final long FRESH_MS = 10 * 60_000, SPARING_MS = 30 * 60_000, RETRY_MS = 70_000;
    private static final String KEY = "shown", ANSWERED = "answered";

    interface Host {
        /** The session, or 0. */
        long handle();
        /** Whether the list is in front and the session connected. */
        boolean ready();
        boolean sparing();
        void face(TextView view, String person);
        /** The one-to-one chat with a person, or null. Called on a worker. */
        String chat(String person);
        /** Looks for a person there is no chat with yet, to start one. */
        void find(String name, Consumer<String> open);
        void changed();
        void note(String text);
        /** Whether "Allow sending" is on. */
        boolean sending();
        /** Lets the person pick a photo for their story, which comes back to {@link #picked}. */
        void pick();
    }

    private final Activity activity;
    private final Host host;
    /** Two, so that a tapped story does not wait for the row. */
    private final ExecutorService workers = Executors.newFixedThreadPool(2);
    private final Set<String> opened = new HashSet<>();
    /** Whom the last list named, read by the workers that fetch faces. */
    private volatile Set<String> named = Collections.emptySet();
    private List<Stories.Person> people = new ArrayList<>();
    private long session, dueAt;
    /** Implementation choices: how often a new note is looked for, and how long between. */
    private static final int LOOKS = 4;
    private static final long LOOK_MS = 4_000;

    private boolean loading, disposed, settled;
    /** The own note that was sent and that the server has not told of yet. */
    private Stories.Card sent;
    private StoryScreen showing;
    /** What the account had up before a change that is on its way. */
    private List<Stories.Card> before;
    private NoteSheet sheet;
    private final Palette palette;
    /** What the person puts up or takes down does not wait behind the pictures and cards of the row. */
    private final ExecutorService changes = Executors.newSingleThreadExecutor();
    private final StoryCompose compose;

    StoryFeed(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.host = host;
        this.palette = palette;
        compose = new StoryCompose(activity, palette, this::change, new StoryCompose.Host() {
            @Override public long handle() { return host.handle(); }
            @Override public void note(String text) { host.note(text); }
            @Override public void changed() { again(); }
            @Override public void sent(String text, SongPicker.Song song) { mine(text, song); }
            @Override public Stories.Person me() {
                for (Stories.Person person : people) if (person.own) return person;
                return null;
            }
            @Override public void face(TextView view, String person) { host.face(view, person); }
            @Override public void failed() { undo(); }
        });
    }

    static boolean chosen(Context context) { return preferences(context).getBoolean(KEY, false); }

    static void choose(Context context, boolean on) { preferences(context).edit().putBoolean(KEY, on).apply(); }

    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("stories", Context.MODE_PRIVATE);
    }

    /** The notes answered from here, by card. The server's list does not say. */
    private Set<String> answered() { return preferences(activity).getStringSet(ANSWERED, Collections.<String>emptySet()); }

    /** Forgets the answered notes that are gone. */
    private void forget(List<Stories.Person> all) {
        Set<String> kept = new HashSet<>();
        for (Stories.Person person : all) {
            Stories.Card note = person.noteCard();
            if (note != null && note.answered) kept.add(note.id);
            // Not read this time: nothing is known of it.
            if (person.up && person.cards == null) return;
        }
        if (!kept.equals(answered())) preferences(activity).edit().putStringSet(ANSWERED, kept).apply();
    }

    /** Whether more of the row is still on its way for the first time. */
    boolean coming() { return !disposed && !settled && chosen(activity); }

    private void settle() {
        if (settled) return;
        settled = true;
        host.changed();
    }

    /** Everyone the server named for the row, or null while this is off. Asks again when it is time. */
    List<Stories.Person> people() {
        if (disposed || !chosen(activity)) {
            people = new ArrayList<>();
            named = Collections.emptySet();
            dueAt = 0;
            return null;
        }
        long handle = host.handle();
        if (handle != session) {
            session = handle;
            dueAt = 0;
            settled = false;
        }
        if (!loading && handle != 0 && SystemClock.elapsedRealtime() >= dueAt && host.ready()) load(handle);
        return people;
    }

    private void load(long handle) {
        loading = true;
        run(() -> {
            String[] lines = null;
            try { lines = NativeStories.trayNative(handle); }
            catch (RuntimeException | LinkageError failed) { /* Tried again later. */ }
            List<Stories.Person> found = Stories.people(lines);
            if (found != null) {
                Stories.Person own = own(handle);
                if (own != null) found.add(0, own);
            }
            if (found != null) for (Stories.Person person : found) person.thread = host.chat(person.id);
            activity.runOnUiThread(() -> arrived(handle, found));
        });
    }

    /** The account itself, or null. On a worker. */
    private static Stories.Person own(long handle) {
        List<Stories.Person> found = null;
        try { found = Stories.people(NativeStories.ownNative(handle)); }
        catch (RuntimeException | LinkageError failed) { /* The row goes without. */ }
        if (found == null || found.isEmpty()) return null;
        found.get(0).own = true;
        return found.get(0);
    }

    /** Reads what the account has up again, after a change to it. */
    private void again() { again(LOOKS); }

    private void again(int looks) {
        long handle = host.handle();
        if (!current(handle)) return;
        run(() -> {
            Stories.Person own = own(handle);
            activity.runOnUiThread(() -> {
                if (!current(handle)) return;
                if (own == null) {
                    later(looks);
                    return;
                }
                Runnable swap = () -> {
                    if (sent != null) {
                        Stories.Card note = own.noteCard();
                        if (note != null && note.arrived(sent)) sent = null;
                        else {
                            // The server does not tell of it yet: what was sent stays, and is heard, until it does.
                            later(looks);
                            if (looks > 0) return;
                            sent = null;
                        }
                    }
                    // The row may have been read anew meanwhile.
                    for (int i = 0; i < people.size(); i++) if (people.get(i).own) people.remove(i--);
                    people.add(0, own);
                    host.changed();
                };
                if (own.up) read(handle, Collections.singletonList(own), swap);
                else swap.run();
            });
        });
    }

    private void later(int looks) {
        if (looks > 0) new Handler(Looper.getMainLooper()).postDelayed(() -> again(looks - 1), LOOK_MS);
    }

    private boolean current(long handle) { return !disposed && handle == session && chosen(activity); }

    private void arrived(long handle, List<Stories.Person> found) {
        loading = false;
        dueAt = SystemClock.elapsedRealtime() + (found == null ? RETRY_MS : host.sparing() ? SPARING_MS : FRESH_MS);
        if (found == null) settle();
        if (found == null || !current(handle)) return;
        // What was there stays until the new cards come, so the row does not blink.
        Map<String, List<Stories.Card>> held = new HashMap<>();
        for (Stories.Person person : people) {
            if (person.cards == null) continue;
            held.put(person.id, person.cards);
            for (Stories.Card card : person.cards) if (card.seen) opened.add(card.id);
        }
        Set<String> names = new HashSet<>();
        for (Stories.Person person : found) {
            names.add(person.id);
            if (person.up) person.cards = held.get(person.id);
        }
        named = names;
        people = found;
        host.changed();
        cards(handle, found, Stories.groups(found), 0);
    }

    /** One group after another, each shown as it comes. */
    private void cards(long handle, List<Stories.Person> of, List<List<Stories.Person>> groups, int at) {
        if (!current(handle) || of != people) return;
        if (at == groups.size()) {
            forget(of);
            settle();
            return;
        }
        read(handle, groups.get(at), () -> {
            if (of != people) return;
            host.changed();
            cards(handle, of, groups, at + 1);
        });
    }

    private void read(long handle, List<Stories.Person> group, Runnable then) {
        StringBuilder ids = new StringBuilder();
        for (Stories.Person person : group) ids.append(ids.length() == 0 ? "" : ",").append(person.id);
        run(() -> {
            String[] lines = null;
            try { lines = NativeStories.cardsNative(handle, ids.toString()); }
            catch (RuntimeException | LinkageError failed) { /* Theirs stay as they were. */ }
            String[] got = lines;
            activity.runOnUiThread(() -> {
                if (!current(handle)) return;
                Stories.fill(group, got, opened);
                Set<String> answered = answered();
                for (Stories.Person person : group) {
                    Stories.Card note = person.noteCard();
                    if (note != null) note.answered = answered.contains(note.id);
                }
                then.run();
            });
        });
    }

    /** Opens what this person has up, going on to the others of the row, or else their chat. */
    void open(Stories.Person person, List<Stories.Person> row, Consumer<String> message) {
        if (busy()) return;
        if (person.own) {
            own(person);
            return;
        }
        if (person.up && person.cards == null) {
            long handle = host.handle();
            read(handle, Collections.singletonList(person), () -> {
                host.changed();
                if (person.cards == null) host.note("Couldn’t load story");
                else if (host.ready()) open(person, row, message);
            });
            return;
        }
        List<Stories.Person> viewable = Stories.viewable(row);
        if (!viewable.contains(person)) {
            if (person.noteCard() != null) openNote(person, message);
            else message(person, message);
            return;
        }
        view(viewable, person, message);
    }

    private boolean busy() { return disposed || showing != null || sheet != null || compose.showing(); }

    /** Opens the note of this person; without one of their own the account writes it. */
    void openNote(Stories.Person person, Consumer<String> message) {
        if (busy()) return;
        if (person.noteCard() == null) {
            if (!person.own) return;
            if (host.sending()) compose.write();
            else host.note("Turn on Allow sending in Settings first.");
            return;
        }
        sheet = NoteSheet.show(activity, palette, person, this::run, new NoteSheet.Host() {
            @Override public long handle() { return host.handle(); }
            @Override public void face(TextView view, String id) { host.face(view, id); }
            @Override public boolean sending() { return host.sending(); }
            @Override public void note(String text) { host.note(text); }
            @Override public void message(Stories.Person to) { StoryFeed.this.message(to, message); }
            @Override public void answered(Stories.Card note) {
                note.answered = true;
                Set<String> all = new HashSet<>(StoryFeed.this.answered());
                all.add(note.id);
                preferences(activity).edit().putStringSet(ANSWERED, all).apply();
                if (!disposed) host.changed();
            }
            @Override public void write() { compose.write(); }
            @Override public void delete(Stories.Card note) { remove(note); }
        }, () -> {
            sheet = null;
            if (!disposed) host.changed();
        });
    }

    /** The own note as it will be, in the row from the tap on. What the server has replaces it. */
    private void mine(String text, SongPicker.Song song) {
        for (Stories.Person person : people) {
            if (!person.own) continue;
            List<Stories.Card> cards = new ArrayList<>(person.stories());
            sent = null;
            if (text != null) {
                sent = new Stories.Card("", System.currentTimeMillis() / 1000, true, false, "note",
                        song == null ? "" : song.title, song == null ? "" : song.artist, song == null ? -1 : song.from, text);
                sent.tune = song == null ? null : song.id;
                cards.add(0, sent);
            }
            before = person.cards;
            person.cards = cards;
            host.changed();
        }
    }

    private void undo() {
        sent = null;
        for (Stories.Person person : people) if (person.own) person.cards = before;
        if (!disposed) host.changed();
    }

    private void remove(Stories.Card note) {
        long handle = host.handle();
        mine(null, null);
        change(() -> {
            int done = StoryCompose.made(() -> NativeStories.deleteNative(handle, note.id));
            activity.runOnUiThread(() -> {
                if (disposed) return;
                if (done == NativeStories.NOT_DONE) undo();
                host.note(done == NativeStories.DONE ? "Your note was deleted." : done == NativeStories.NOT_DONE ? "Couldn’t delete it"
                        : "Couldn’t confirm that it was deleted");
                again();
            });
        });
    }

    /** The account's own: see it, or put something up. */
    private void own(Stories.Person person) {
        boolean some = person.hasStory();
        if (!host.sending()) {
            if (some) view(Collections.singletonList(person), person, null);
            else host.note("Turn on Allow sending in Settings first.");
            return;
        }
        compose.choose(some ? () -> view(Collections.singletonList(person), person, null) : null, host::pick);
    }

    /** A photo the person picked for their story, its bytes read on a worker. */
    void picked(java.util.concurrent.Callable<byte[]> source) {
        run(() -> {
            byte[] raw = null;
            try { raw = source.call(); }
            catch (Exception | OutOfMemoryError unreadable) { /* Said by the next step. */ }
            byte[] read = raw;
            activity.runOnUiThread(() -> { if (!disposed && chosen(activity)) compose.photo(read); });
        });
    }

    private void view(List<Stories.Person> viewable, Stories.Person person, Consumer<String> message) {
        showing = StoryScreen.show(activity, viewable, person, this::run, new StoryScreen.Host() {
            @Override public boolean sending() { return host.sending(); }
            @Override public void note(String text) { host.note(text); }
            @Override public void removed() { again(); }
            @Override public long handle() { return host.handle(); }
            @Override public void face(TextView view, String id) { host.face(view, id); }
            @Override public void message(Stories.Person to) { StoryFeed.this.message(to, message); }
        }, () -> {
            showing = null;
            if (!disposed) host.changed();
        });
    }

    private void message(Stories.Person person, Consumer<String> open) {
        if (person.thread != null) open.accept(person.thread);
        else host.find(person.name, open);
    }

    /** The picture of someone who is in no chat here, or null. On a worker. */
    byte[] face(long handle, String person) {
        return named.contains(person) ? NativeStories.faceNative(handle, person) : null;
    }

    private void run(Runnable work) {
        try { workers.execute(work); }
        catch (RejectedExecutionException closed) { /* The screen has gone. */ }
    }

    private void change(Runnable work) {
        try { changes.execute(work); }
        catch (RejectedExecutionException closed) { /* The screen has gone. */ }
    }

    void pause() {
        if (showing != null) showing.dismiss();
        if (sheet != null) sheet.dismiss();
    }

    void dispose() {
        disposed = true;
        pause();
        compose.dismiss();
        workers.shutdown();
        changes.shutdown();
    }
}
