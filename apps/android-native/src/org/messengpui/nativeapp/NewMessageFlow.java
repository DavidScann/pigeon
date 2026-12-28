package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;

/**
 * The state of one "New message" screen: saved chats first, then the server's people, then opening or
 * creating the chat that was picked. No Android types, so a host test can drive it. All calls, including
 * every callback, happen on one thread.
 *
 * <p>Given a set of people to leave out, it picks several instead: only server people are listed, a pick
 * toggles, and nothing is created or opened here.
 */
final class NewMessageFlow {
    static final long DEBOUNCE_MS = 300, RESULT_POLL_MS = 200, SEARCH_TIMEOUT_MS = 10_000;
    static final long APPEAR_POLL_MS = 500, APPEAR_TIMEOUT_MS = 15_000;
    static final int MAX_CHOSEN = 50;
    /** Most people offered before anything is typed. */
    static final int SUGGESTED = 30;
    static final String PICK_OFFLINE = "Offline. People can only be picked while connected.";
    static final String TOO_MANY = "No more people can be picked.";

    static final String HINT = "Type a name to find people.";
    static final String SEARCHING = "Searching…";
    static final String NONE = "No people found";
    static final String FAILED = "Could not search for more people. Check the connection and try again.";
    static final String OFFLINE = "You’re offline. Showing recent chats.";
    static final String SENDING_OFF = "To start a new chat, turn on Allow sending in Settings.";
    static final String NOT_SENT = "You are offline. Nothing was sent.";
    static final String REFUSED = "Could not start the chat. Nothing was sent. Search again to retry.";
    static final String STARTING = "Starting the chat…";
    static final String REJECTED = "The chat could not be created.";
    static final String NOT_APPEARED =
            "The chat has not appeared yet. It may still show up in Chats. Nothing will be sent again.";

    /**
     * A saved chat ({@code userId} null), a person from the server ({@code thread} null without a chat) or one
     * suggested from this device. {@code picture} names a picture saved on this device; server people have none.
     */
    static final class Person {
        final String userId, name, context, thread, picture;

        Person(String userId, String name, String context, String thread) {
            this(userId, name, context, thread, null);
        }

        Person(String userId, String name, String context, String thread, String picture) {
            this.userId = userId;
            this.name = name;
            this.context = context;
            this.thread = thread;
            this.picture = picture;
        }
    }

    /**
     * The people read from this device, as three strings each: ID, name and one-to-one chat (empty when only
     * known from a group). Their order is kept. Anything else is nobody.
     */
    static List<Person> suggestions(String[] read) {
        List<Person> people = new ArrayList<>();
        if (read == null || read.length % 3 != 0) return people;
        for (int i = 0; i < read.length; i += 3) {
            String id = read[i], thread = read[i + 2].isEmpty() ? null : read[i + 2];
            people.add(new Person(id, read[i + 1], "", thread,
                    thread == null ? NativeInboxAdapter.PERSON + id : thread));
        }
        return people;
    }

    interface Port {
        boolean online();
        boolean sendingAllowed();
        void savedChats(String query, Consumer<List<Person>> done);
        /**
         * People from the chats saved on this device, never from a request: one-to-one chats newest first, then,
         * with {@code groupMembers}, people from recent groups.
         */
        void suggested(boolean groupMembers, Consumer<List<Person>> done);
        /** A search number, or 0 when the session refused. */
        long search(String query);
        /** Null while pending, else the state followed by four strings for each person. */
        String[] result(long search);
        void findChat(String userId, Consumer<String> done);
        /** A request number, or 0 when nothing was queued. */
        long create(long search, String userId);
        String createState(long create);
    }

    interface Timer {
        long now();
        void post(Runnable task, long delayMs);
        void cancel(Runnable task);
    }

    interface Screen {
        /** {@code suggested} is shown only while nothing is typed; the other two lists are empty then. */
        void show(List<Person> saved, List<Person> more, List<Person> suggested, String status, boolean busy);
        /** Ask before creating a chat; exactly one of the two runs. */
        void confirm(Person person, Runnable yes, Runnable no);
        void open(String thread);
    }

    private enum Server { NONE, PENDING, DONE, FAILED, OFFLINE }

    private final Port port;
    private final Timer timer;
    private final Screen screen;
    private final Runnable debounced = this::search;
    /** Null unless several people are being picked. */
    private final Set<String> excluded;
    private final Map<String, Person> chosen = new LinkedHashMap<>();
    private Runnable poll, appear;
    private List<Person> saved = Collections.emptyList(), found = Collections.emptyList();
    private List<Person> suggested = Collections.emptyList();
    private Server server = Server.NONE;
    private String term = "", notice;
    /** Who the search was opened for: picked once found, unless something else is typed or picked first. */
    private String wanted;
    private boolean savedDone, busy, closed;
    private long generation, search;

    NewMessageFlow(Port port, Timer timer, Screen screen) {
        this(port, timer, screen, null);
    }

    NewMessageFlow(Port port, Timer timer, Screen screen, Set<String> excluded) {
        this.excluded = excluded;
        this.port = port;
        this.timer = timer;
        this.screen = screen;
    }

    void start() {
        render();
        // Read once from this device. It says nothing to the server, so typing is still what starts a search.
        port.suggested(picking(), people -> {
            if (closed) return;
            suggested = people;
            render();
        });
    }

    boolean picking() { return excluded != null; }

    List<Person> chosen() { return new ArrayList<>(chosen.values()); }

    void want(String userId) { wanted = userId; }

    void query(String text) {
        String next = text == null ? "" : text.trim();
        if (closed || busy || next.equals(term)) return;
        if (!term.isEmpty()) wanted = null;
        term = next;
        ++generation;
        cancelSearch();
        saved = Collections.emptyList();
        found = Collections.emptyList();
        server = Server.NONE;
        savedDone = false;
        notice = null;
        search = 0;
        render();
        if (!term.isEmpty()) timer.post(debounced, DEBOUNCE_MS);
    }

    private void search() {
        if (closed) return;
        long version = generation;
        if (!port.online()) {
            server = Server.OFFLINE;
        } else {
            search = port.search(term);
            server = search == 0 ? Server.FAILED : Server.PENDING;
            if (search != 0) awaitResult(version, search, timer.now() + SEARCH_TIMEOUT_MS);
        }
        if (picking()) {
            savedDone = true;
        } else {
            port.savedChats(term, rows -> {
                if (closed || version != generation) return;
                saved = rows;
                savedDone = true;
                render();
            });
        }
        render();
    }

    private void awaitResult(long version, long id, long deadline) {
        poll = () -> {
            if (closed || version != generation) return;
            String[] result = port.result(id);
            if (result == null && timer.now() < deadline) {
                timer.post(poll, RESULT_POLL_MS);
                return;
            }
            if (result != null && result.length > 0 && "done".equals(result[0]) && result.length % 4 == 1) {
                List<Person> people = new ArrayList<>();
                for (int i = 1; i < result.length; i += 4)
                    people.add(new Person(result[i], result[i + 1], result[i + 2],
                            result[i + 3].isEmpty() ? null : result[i + 3]));
                found = people;
                server = Server.DONE;
            } else {
                server = Server.FAILED;
            }
            render();
            String who = wanted;
            wanted = null;
            if (who != null) for (Person person : found) if (who.equals(person.userId)) {
                pick(person);
                break;
            }
        };
        timer.post(poll, RESULT_POLL_MS);
    }

    /** Server people who are not already listed among the saved chats. */
    private List<Person> more() {
        Set<String> listed = new HashSet<>();
        for (Person row : saved) listed.add(row.thread);
        List<Person> out = new ArrayList<>();
        for (Person person : found) {
            if (picking() && (excluded.contains(person.userId) || chosen.containsKey(person.userId))) continue;
            if (!listed.contains(person.userId) && (person.thread == null || !listed.contains(person.thread)))
                out.add(person);
        }
        return out;
    }

    /** The suggestions, without anyone who cannot be picked or already is. Only while nothing is typed. */
    private List<Person> offered() {
        List<Person> out = new ArrayList<>();
        if (!term.isEmpty()) return out;
        for (Person person : suggested)
            if (!picking() || !excluded.contains(person.userId) && !chosen.containsKey(person.userId)) out.add(person);
        return out;
    }

    private void render() {
        if (closed) return;
        List<Person> more = more(), offered = offered();
        List<Person> first = picking() ? chosen() : saved;
        String status;
        if (notice != null) status = notice;
        else if (term.isEmpty()) status = offered.isEmpty() ? HINT : "";
        else if (server == Server.OFFLINE) status = picking() ? PICK_OFFLINE : OFFLINE;
        else if (server == Server.FAILED) status = FAILED;
        else if (server != Server.DONE || !savedDone) status = SEARCHING;
        else status = saved.isEmpty() && more.isEmpty() ? NONE : "";
        screen.show(first, more, offered, status, busy);
    }

    private void settle(String message) {
        busy = false;
        notice = message;
        render();
    }

    void pick(Person person) {
        if (closed || busy || person == null) return;
        wanted = null;
        if (picking()) {
            toggle(person);
            return;
        }
        if (person.thread != null) {
            open(person.thread);
            return;
        }
        busy = true;
        notice = null;
        render();
        long version = generation, from = search;
        port.findChat(person.userId, thread -> {
            if (closed || version != generation) return;
            if (thread != null) open(thread);
            else if (!port.sendingAllowed()) settle(SENDING_OFF);
            else if (!port.online()) settle(NOT_SENT);
            else {
                boolean[] answered = {false};
                screen.confirm(person, () -> {
                    if (answered[0] || closed) return;
                    answered[0] = true;
                    create(from, person.userId);
                }, () -> {
                    if (answered[0] || closed) return;
                    answered[0] = true;
                    settle(null);
                });
            }
        });
    }

    private void toggle(Person person) {
        if (person.userId == null || excluded.contains(person.userId)) return;
        notice = null;
        if (chosen.remove(person.userId) == null) {
            if (chosen.size() >= MAX_CHOSEN) notice = TOO_MANY;
            else chosen.put(person.userId, person);
        }
        render();
    }

    private void create(long from, String userId) {
        // The switch or the connection may have changed while the question was open.
        if (!port.sendingAllowed()) {
            settle(SENDING_OFF);
            return;
        }
        if (!port.online()) {
            settle(NOT_SENT);
            return;
        }
        long request = port.create(from, userId);
        if (request == 0) {
            settle(REFUSED);
            return;
        }
        notice = STARTING;
        render();
        long started = timer.now();
        appear = () -> {
            if (closed) return;
            String state = port.createState(request);
            if ("failed".equals(state)) {
                settle(REJECTED);
                return;
            }
            port.findChat(userId, thread -> {
                if (closed) return;
                boolean late = timer.now() - started >= APPEAR_TIMEOUT_MS;
                // A second request may still be outstanding while the first chat row is already here.
                boolean settled = !"queued".equals(state) && !"sent".equals(state);
                if (thread != null && (settled || late)) open(thread);
                else if (late) settle(NOT_APPEARED);
                else timer.post(appear, APPEAR_POLL_MS);
            });
        };
        timer.post(appear, APPEAR_POLL_MS);
    }

    private void open(String thread) {
        close();
        screen.open(thread);
    }

    private void cancelSearch() {
        timer.cancel(debounced);
        if (poll != null) timer.cancel(poll);
        poll = null;
    }

    void close() {
        if (closed) return;
        closed = true;
        cancelSearch();
        if (appear != null) timer.cancel(appear);
        appear = null;
    }

    /** Up to two initials, for a person shown without a picture. */
    static String initials(String name) {
        String[] words = name == null ? new String[0] : name.trim().split("\\s+");
        if (words.length == 0 || words[0].isEmpty()) return "?";
        StringBuilder out = new StringBuilder().appendCodePoint(words[0].codePointAt(0));
        if (words.length > 1) out.appendCodePoint(words[words.length - 1].codePointAt(0));
        return out.toString().toUpperCase(java.util.Locale.ROOT);
    }
}
