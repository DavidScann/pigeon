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
        public boolean show(int size) {
            did.add("show " + size);
            return !refuses;
        }
        public void send(int size) { did.add("send " + size); }
        public void end(boolean thrownAway) { did.add(thrownAway ? "away" : "end"); }
    }

    private static void did(Fake fake, String label, String... expected) {
        check(fake.did.equals(Arrays.asList(expected)), label + ": " + fake.did);
    }

    public static void main(String[] args) {
        Fake fake = new Fake();
        HoldToSize hold = new HoldToSize(fake, 100);

        hold.down(0, 0);
        check(hold.up() && !hold.holding(), "a short press is the button's tap");
        did(fake, "a tap sends nothing here");
        check(!hold.up(), "lifting twice is not a second tap");

        for (int rests = 1; rests <= 5; rests++) {
            fake.did.clear();
            hold.down(0, 0);
            for (int i = 0; i < rests; i++) hold.rest();
            check(hold.holding() && !hold.up(), "a held press is not a tap");
            check(!hold.up(), "nothing left");
            hold.rest();
            int size = Math.min(rests, 3);
            check(fake.did.size() == size + 2 && fake.did.get(size + 1).equals("send " + size)
                    && fake.did.get(size).equals("end"), "one send of the size reached " + fake.did);
        }

        fake.did.clear();
        hold.down(0, 0);
        hold.rest();
        hold.move(0, -101);
        check(hold.leaving(), "slid away");
        hold.rest();
        check(!hold.up(), "not a tap");
        did(fake, "slid away sends nothing and grows no more", "show 1", "away");

        fake.did.clear();
        hold.down(0, 0);
        hold.rest();
        hold.move(0, -101);
        hold.move(5, 5);
        hold.rest();
        hold.up();
        did(fake, "slid back sends", "show 1", "show 2", "end", "send 2");

        fake.did.clear();
        hold.down(0, 0);
        hold.move(101, 0);
        hold.rest();
        check(!hold.up(), "gone before it was held");
        did(fake, "neither a tap nor a send");

        fake.did.clear();
        hold.down(0, 0);
        hold.move(60, 60);
        check(hold.up(), "a small wobble is still a tap");

        fake.did.clear();
        hold.down(0, 0);
        hold.rest();
        hold.cancel();
        hold.rest();
        check(!hold.up(), "cancelled");
        did(fake, "a lost touch sends nothing", "show 1", "end");

        fake.did.clear();
        fake.refuses = true;
        hold.down(0, 0);
        hold.rest();
        hold.rest();
        check(!hold.up(), "refused is not a tap");
        did(fake, "a chat that cannot take it", "show 1", "end");
        System.out.println("HoldToSizeTest ok (" + checks + " checks)");
    }
}
