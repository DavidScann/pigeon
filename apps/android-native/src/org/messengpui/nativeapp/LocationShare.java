package org.messengpui.nativeapp;

/**
 * Sharing where the person is now, from the tap on "Location" to the one send. No Android types, so a host test
 * can drive it.
 *
 * <p>The rules: the place is read only after that tap, for at most {@link #FIX_LIMIT_MS}, and the listener is
 * removed however the wait ends; one fix is taken; only the question's own button sends it, at most once; and
 * the fix is held only while the question is open. Nothing here logs or stores it.
 */
final class LocationShare {
    /** How long a fix is waited for. */
    static final long FIX_LIMIT_MS = 20_000;
    /** An older position is where the person was, not where they are. An implementation choice. */
    static final long OLDEST_FIX_MS = 60_000;
    /** How long the question may be answered: a place shown longer ago is not "current". An implementation choice. */
    static final long QUESTION_LIMIT_MS = 120_000;
    /** How often the chat and the time limits are looked at. */
    static final long TICK_MS = 500;

    static final String QUESTION = "Send your current location?", SEND = "Send current location",
            OPEN_MAPS = "Open in maps", CANCEL = "Cancel", SETTINGS = "Settings",
            WAITING = "Finding your location\u2026";

    /** Why nothing can be offered, and where to change that. */
    enum Problem {
        DENIED("Allow location access", "This app may not read your location. Allow it in the app\u2019s settings,"
                + " then try again.", true),
        OFF("Location is off", "Turn on location on this phone, then try again.", false),
        NO_FIX("Couldn\u2019t find your location", "Your phone gave no position in time. Try again where the signal is"
                + " better, or check the location settings.", false),
        OLD("Get your location again", "That position is too old to send as your current one.", false);

        final String title, message;
        /** Whether the setting to change is this app's own, not the phone's location switch. */
        final boolean appSettings;

        Problem(String title, String message, boolean appSettings) {
            this.title = title;
            this.message = message;
            this.appSettings = appSettings;
        }
    }

    /** One position. {@code accuracy} is its radius in metres. */
    static final class Fix {
        final double latitude, longitude;
        final float accuracy;

        Fix(double latitude, double longitude, float accuracy) {
            this.latitude = latitude;
            this.longitude = longitude;
            this.accuracy = accuracy;
        }

        String coordinates() { return degrees(latitude) + ", " + degrees(longitude); }

        /** For another app's map: the two numbers and nothing else. */
        String geoUri() {
            String point = degrees(latitude) + "," + degrees(longitude);
            return "geo:" + point + "?q=" + point;
        }

        @Override public String toString() { return "Fix"; }
    }

    /** The phone and the screen. Every call is made on the main thread. */
    interface Host {
        /** Whether the chat the tap was made in is still the open one. */
        boolean chatOpen();
        /** Whether the app may read an approximate position. */
        boolean permitted();
        void askPermission();
        boolean locationOn();
        /** Starts listening for positions. False when there is nothing to listen to. */
        boolean listen();
        /** Stops listening. Safe to call at any time. */
        void unlisten();
        /** Runs {@code tick} once, {@link #TICK_MS} from now, instead of any tick already waiting. */
        void tickLater(Runnable tick);
        void noTick();
        /** A clock that runs while the phone sleeps. */
        long nowMs();
        void showWaiting();
        void showQuestion(Fix fix);
        void showProblem(Problem problem);
        /** Takes down whatever this flow is showing. */
        void close();
        /** Hands the place to the chat once. False when nothing was queued. */
        boolean send(Fix fix);
    }

    private enum State { IDLE, PERMISSION, FINDING, ASKING }

    private final Host host;
    private State state = State.IDLE;
    private Fix fix;
    private long since;

    LocationShare(Host host) { this.host = host; }

    boolean asking() { return state == State.ASKING; }

    /** The tap on "Location". */
    void start() {
        end();
        if (!host.chatOpen()) return;
        if (host.permitted()) find();
        else {
            state = State.PERMISSION;
            host.askPermission();
        }
    }

    /** Android's answer to {@link Host#askPermission}. */
    void permission(boolean granted) {
        if (state != State.PERMISSION) return;
        state = State.IDLE;
        if (!host.chatOpen()) return;
        if (granted && host.permitted()) find();
        else host.showProblem(Problem.DENIED);
    }

    private void find() {
        if (!host.locationOn()) {
            host.showProblem(Problem.OFF);
            return;
        }
        state = State.FINDING;
        since = host.nowMs();
        host.showWaiting();
        boolean listening = host.listen();
        if (state != State.FINDING) return;
        if (!listening) {
            end();
            host.showProblem(Problem.NO_FIX);
            return;
        }
        host.tickLater(this::tick);
    }

    /**
     * A position from the phone. One that is not a place, has no stated accuracy or is old is passed over and
     * the wait goes on.
     */
    void position(double latitude, double longitude, boolean hasAccuracy, float accuracy, long ageMs) {
        if (state != State.FINDING) return;
        if (!valid(latitude, longitude) || !hasAccuracy || !(accuracy >= 0) || Float.isInfinite(accuracy)
                || ageMs > OLDEST_FIX_MS) return;
        stopReading();
        if (!host.chatOpen()) {
            end();
            return;
        }
        state = State.ASKING;
        since = host.nowMs();
        fix = new Fix(latitude, longitude, accuracy);
        host.close();
        host.showQuestion(fix);
        host.tickLater(this::tick);
    }

    private void tick() {
        if (state != State.FINDING && state != State.ASKING) return;
        long waited = host.nowMs() - since;
        if (!host.chatOpen()) end();
        else if (state == State.FINDING && waited >= FIX_LIMIT_MS) {
            end();
            host.showProblem(host.locationOn() ? Problem.NO_FIX : Problem.OFF);
        } else if (state == State.ASKING && waited >= QUESTION_LIMIT_MS) {
            end();
            host.showProblem(Problem.OLD);
        } else host.tickLater(this::tick);
    }

    /** The question's send button. A press after the first, or after the question ended, does nothing. */
    void sendPressed() {
        if (state != State.ASKING) return;
        if (!host.chatOpen()) {
            end();
            return;
        }
        if (host.nowMs() - since >= QUESTION_LIMIT_MS) {
            end();
            host.showProblem(Problem.OLD);
            return;
        }
        Fix sending = fix;
        // Not ASKING while the chat takes it, so nothing on the way can press again.
        state = State.IDLE;
        fix = null;
        if (host.send(sending)) end();
        else {
            // Nothing was queued, so the question stays and may be answered again.
            state = State.ASKING;
            fix = sending;
        }
    }

    /** The screen is no longer in front: a position is not read behind it. A question stays for "Open in maps". */
    void paused() {
        if (state == State.FINDING) end();
    }

    /** Cancel, leaving the chat, app lock or the screen closing. */
    void end() {
        state = State.IDLE;
        fix = null;
        stopReading();
        host.close();
    }

    private void stopReading() {
        host.unlisten();
        host.noTick();
    }

    /** A point on the globe that is not 0, 0, which is what a phone without a position tends to say. */
    static boolean valid(double latitude, double longitude) {
        return Math.abs(latitude) <= 90 && Math.abs(longitude) <= 180
                && (micro(latitude) != 0 || micro(longitude) != 0);
    }

    private static long micro(double degrees) { return Math.round(Math.abs(degrees) * 1e6); }

    /** At most six decimals and always a point, whatever the phone's language. As the message states it. */
    static String degrees(double degrees) {
        long micro = micro(degrees);
        String out = (degrees < 0 && micro != 0 ? "-" : "") + micro / 1_000_000 + "."
                + Long.toString(1_000_000 + micro % 1_000_000).substring(1);
        int end = out.length();
        while (out.charAt(end - 1) == '0') end--;
        if (out.charAt(end - 1) == '.') end--;
        return out.substring(0, end);
    }

    /** What the question says under its title. */
    static String question(String chat, Fix fix) {
        String to = chat == null || chat.trim().isEmpty() ? "this chat" : chat.trim();
        return "To " + to + "\n\n" + fix.coordinates() + "\nAccurate to about "
                + Math.max(1, (long) Math.ceil(fix.accuracy)) + " m\n\nThose who see it can keep it. It can\u2019t be"
                + " taken back.";
    }
}
