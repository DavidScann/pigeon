package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** The held quick reaction: tap left alone, sizes in order, one send on release, nothing when slid away. */
public final class HoldToSizeTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        checks++;
        if (!condition) throw new AssertionError(label);
    }

    private static final class Fake implements HoldToSize.Holder {
        final List<String> did = new ArrayList<>();
        boolean refuses;
        public boolean begin() {
            did.add("begin");
            return !refuses;
        }
        public void send(int size) { did.add("send " + size); }
        public void drop() { did.add("drop"); }
        public void pop() { did.add("pop"); }
    }

    private static void did(Fake fake, String label, String... expected) {
        check(fake.did.equals(Arrays.asList(expected)), label + ": " + fake.did);
        fake.did.clear();
    }

    public static void main(String[] args) {
        Fake fake = new Fake();
        HoldToSize hold = new HoldToSize(fake, 100);

        hold.down(0, 0);
        check(hold.up() && !hold.holding(), "a short press is the button's tap");
        did(fake, "a tap sends nothing here");
        check(!hold.up(), "lifting twice is not a second tap");

        int last = 0;
        for (long held = 0; held < HoldToSize.GROWS_MILLIS; held += 100) {
            hold.down(0, 0);
            hold.rest(1000);
            check(hold.grow(1000 + held) == held && hold.holding(), "it grows while it is held");
            check(!hold.up() && !hold.up(), "a held press is not a tap");
            int size = HoldToSize.size(held / (float) HoldToSize.GROWS_MILLIS);
            check(size >= last && size <= HoldToSize.LARGEST, "never smaller for holding longer");
            last = size;
            did(fake, "one send of the size reached", "begin", "send " + size);
        }
        check(last == HoldToSize.LARGEST, "the largest is reached before the pop");

        hold.down(0, 0);
        hold.rest(0);
        check(hold.grow(HoldToSize.GROWS_MILLIS) == -1 && !hold.holding() && !hold.up(), "held too long");
        did(fake, "it pops once and sends nothing", "begin", "pop");

        hold.down(0, 0);
        hold.rest(0);
        hold.move(0, -101);
        check(hold.leaving() && !hold.up(), "slid away");
        did(fake, "slid away sends nothing", "begin", "drop");

        hold.down(0, 0);
        hold.rest(0);
        hold.move(0, -101);
        hold.move(5, 5);
        hold.up();
        did(fake, "slid back sends", "begin", "send 1");

        hold.down(0, 0);
        hold.move(101, 0);
        hold.rest(0);
        check(!hold.up(), "gone before it was held");
        did(fake, "neither a tap nor a send");

        hold.down(0, 0);
        hold.move(60, 60);
        check(hold.up(), "a small wobble is still a tap");

        hold.down(0, 0);
        hold.rest(0);
        hold.cancel();
        check(hold.grow(100) == -1 && !hold.up(), "cancelled");
        did(fake, "a lost touch sends nothing", "begin", "drop");

        fake.refuses = true;
        hold.down(0, 0);
        hold.rest(0);
        check(!hold.up(), "refused is not a tap");
        did(fake, "a chat that cannot take it", "begin");
        System.out.println("HoldToSizeTest ok (" + checks + " checks)");
    }
}
