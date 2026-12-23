package org.messengpui.nativeapp;

import android.content.Context;
import android.os.Build;
import android.view.textclassifier.TextClassificationManager;
import android.view.textclassifier.TextClassifier;
import android.view.textclassifier.TextLinks;
import java.io.UnsupportedEncodingException;
import java.net.URLEncoder;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * Where a message holds a street address, as Android's own classifier on this phone says. Nothing is sent by
 * this app. The classifier is asked on a worker, once for each text, and only what it is sure of is marked.
 * Before Android 9 it cannot list links, and nothing is marked.
 *
 * <p>Implementation choice: the bounds and how sure "sure" is are this client's own.
 */
final class StreetAddresses {
    /** A text outside these lengths is not asked about. */
    static final int SHORTEST = 8, LONGEST = 2000;
    /** The longest run of text marked as one address. */
    static final int LONGEST_ADDRESS = 300;
    static final float SURE = 0.85f;
    private static final int REMEMBERED = 300;
    private static final List<int[]> NONE = Collections.emptyList();

    /** One stretch the classifier called an address. */
    static final class Found {
        final int start, end;
        final float score;

        Found(int start, int end, float score) {
            this.start = start;
            this.end = end;
            this.score = score;
        }
    }

    /** Called on a worker. */
    interface Finder { List<Found> find(String text); }

    private final Finder finder;
    private final Executor worker, main;
    // Main thread only.
    private final Map<String, List<int[]>> known = new LinkedHashMap<String, List<int[]>>(16, .75f, true) {
        @Override protected boolean removeEldestEntry(Map.Entry<String, List<int[]>> eldest) {
            return size() > REMEMBERED;
        }
    };
    private final Map<String, List<Consumer<List<int[]>>>> waiting = new HashMap<>();

    StreetAddresses(Finder finder, Executor worker, Executor main) {
        this.finder = finder;
        this.worker = worker;
        this.main = main;
    }

    /** Null where this Android has no way to ask. */
    static StreetAddresses create(Context context, Executor main) {
        if (Build.VERSION.SDK_INT < 28) return null;
        TextClassificationManager manager = context.getSystemService(TextClassificationManager.class);
        if (manager == null) return null;
        ThreadPoolExecutor worker = new ThreadPoolExecutor(1, 1, 10, TimeUnit.SECONDS,
                new ArrayBlockingQueue<Runnable>(40));
        worker.allowCoreThreadTimeOut(true);
        TextClassifier classifier = manager.getTextClassifier();
        return new StreetAddresses(text -> classify(classifier, text), worker, main);
    }

    @android.annotation.TargetApi(28)
    private static List<Found> classify(TextClassifier classifier, String text) {
        TextLinks links = classifier.generateLinks(new TextLinks.Request.Builder(text)
                .setEntityConfig(TextClassifier.EntityConfig.createWithExplicitEntityList(
                        Collections.singletonList(TextClassifier.TYPE_ADDRESS)))
                .build());
        List<Found> found = new ArrayList<>();
        for (TextLinks.TextLink link : links.getLinks())
            found.add(new Found(link.getStart(), link.getEnd(), link.getConfidenceScore(TextClassifier.TYPE_ADDRESS)));
        return found;
    }

    /** Whether a text is worth asking about: of a fitting length, with both a digit and a letter. */
    static boolean possible(String text) {
        if (text == null || text.length() < SHORTEST || text.length() > LONGEST) return false;
        boolean digit = false, letter = false;
        for (int i = 0; i < text.length() && !(digit && letter); i++) {
            char c = text.charAt(i);
            digit |= Character.isDigit(c);
            letter |= Character.isLetter(c);
        }
        return digit && letter;
    }

    /** The stretches to mark, in order: sure, within the text, not too long and not over one another. */
    static List<int[]> sure(String text, List<Found> found) {
        List<Found> sorted = new ArrayList<>(found);
        sorted.sort((a, b) -> Integer.compare(a.start, b.start));
        List<int[]> ranges = new ArrayList<>();
        int after = 0;
        for (Found one : sorted) {
            if (!(one.score >= SURE) || one.start < after || one.end <= one.start || one.end > text.length()
                    || one.end - one.start > LONGEST_ADDRESS) continue;
            ranges.add(new int[] {one.start, one.end});
            after = one.end;
        }
        return ranges;
    }

    /** For another app's map. Everything but the address itself is fixed. */
    static String geo(String address) {
        try {
            String spaced = address.replaceAll("\\s+", " ").trim();
            return "geo:0,0?q=" + URLEncoder.encode(spaced, "UTF-8").replace("+", "%20");
        } catch (UnsupportedEncodingException impossible) {
            throw new AssertionError(impossible);
        }
    }

    /**
     * Main thread. Gives {@code done} the ranges, at once when they are known and later otherwise. It is not
     * called for a text that holds no address, or when the workers are too busy: the next look asks again.
     */
    void find(String text, Consumer<List<int[]>> done) {
        if (!possible(text)) return;
        List<int[]> ranges = known.get(text);
        if (ranges != null) {
            if (!ranges.isEmpty()) done.accept(ranges);
            return;
        }
        List<Consumer<List<int[]>>> others = waiting.get(text);
        if (others != null) {
            others.add(done);
            return;
        }
        List<Consumer<List<int[]>>> asked = new ArrayList<>();
        asked.add(done);
        waiting.put(text, asked);
        try {
            worker.execute(() -> {
                List<int[]> read = NONE;
                try { read = sure(text, finder.find(text)); }
                catch (RuntimeException | LinkageError unavailable) { /* Plain text, as it was. */ }
                List<int[]> result = read;
                main.execute(() -> {
                    known.put(text, result);
                    List<Consumer<List<int[]>>> all = waiting.remove(text);
                    if (all == null || result.isEmpty()) return;
                    for (Consumer<List<int[]>> one : all) one.accept(result);
                });
            });
        } catch (RejectedExecutionException busy) {
            waiting.remove(text);
        }
    }
}
