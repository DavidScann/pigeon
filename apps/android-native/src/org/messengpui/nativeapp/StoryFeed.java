package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.Context;
import android.content.SharedPreferences;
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
    private boolean loading, disposed;
    private StoryScreen showing;
    private final StoryCompose compose;

    StoryFeed(Activity activity, Palette palette, Host host) {
        this.activity = activity;
        this.host = host;
        compose = new StoryCompose(activity, palette, this::run, new StoryCompose.Host() {
            @Override public long handle() { return host.handle(); }
            @Override public void note(String text) { host.note(text); }
            @Override public void changed() { again(); }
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
    private void again() {
        long handle = host.handle();
        if (!current(handle)) return;
        run(() -> {
            Stories.Person own = own(handle);
            if (own == null) return;
            activity.runOnUiThread(() -> {
                if (!current(handle)) return;
                Runnable swap = () -> {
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

    private boolean current(long handle) { return !disposed && handle == session && chosen(activity); }

    private void arrived(long handle, List<Stories.Person> found) {
        loading = false;
        dueAt = SystemClock.elapsedRealtime() + (found == null ? RETRY_MS : host.sparing() ? SPARING_MS : FRESH_MS);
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
        if (disposed || showing != null || compose.showing()) return;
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
            message(person, message);
            return;
        }
        view(viewable, person, message);
    }

    /** The account's own: see it, or put something up. */
    private void own(Stories.Person person) {
        boolean some = person.cards != null && !person.cards.isEmpty();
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
            @Override public void answered(Stories.Card note) {
                note.answered = true;
                Set<String> all = new HashSet<>(StoryFeed.this.answered());
                all.add(note.id);
                preferences(activity).edit().putStringSet(ANSWERED, all).apply();
                if (!disposed) host.changed();
            }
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

    void pause() { if (showing != null) showing.dismiss(); }

    void dispose() {
        disposed = true;
        pause();
        compose.dismiss();
        workers.shutdown();
    }
}
