package org.messengpui.nativeapp;

/** Shared places, received polls and earlier texts, and the lines that stand for them. All made up. */
public final class ReadableContentTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static ReadableContent.Place place(String latitude, String longitude, String name, String address,
            String live) {
        return ReadableContent.Place.parse(new String[] {latitude, longitude, name, address, live});
    }

    public static void main(String[] args) {
        ReadableContent.Place park = place("515000000", "-1250000", "Sample park", "1 Sample Road", "0");
        check("Sample park".equals(park.title()) && "1 Sample Road".equals(park.detail()), "a named place");
        check("geo:51.5000000,-0.1250000?q=51.5000000,-0.1250000".equals(park.geoUri()), park.geoUri());
        check(park.liveLine("12:00").isEmpty(), "not live");
        check(ChatLinks.mappable(park.geoUri()), "what a card builds opens");
        for (String other : new String[] {null, "geo:0,0?q=somewhere", "geo:1,2?q=1,2&z=1", "https://example.org"}) {
            check(!ChatLinks.mappable(other), "nothing else does: " + other);
        }
        ReadableContent.Place bare = place("-900000000", "1800000000", "", "", "0");
        check("Shared location".equals(bare.title()) && "-90.00000, 180.00000".equals(bare.detail()), "coordinates");
        ReadableContent.Place moving = place("7", "-7", "", "", "1");
        check("Live location".equals(moving.title()), "live");
        check("geo:0.0000007,-0.0000007?q=0.0000007,-0.0000007".equals(moving.geoUri()), moving.geoUri());
        check("Live location · received 12:00. Not updated here.".equals(moving.liveLine("12:00")), "never current");
        for (String[] bad : new String[][] {{"900000001", "0"}, {"-900000001", "0"}, {"0", "1800000001"},
                {"0", "-1800000001"}, {"NaN", "0"}, {"1.5", "0"}, {"", "0"}, {"99999999999", "0"}}) {
            check(place(bad[0], bad[1], "", "", "0") == null, "out of range: " + bad[0] + " " + bad[1]);
        }
        check(ReadableContent.Place.parse(null) == null, "none");
        check(ReadableContent.Place.parse(new String[] {"0", "0", "", ""}) == null, "short");
        check(ReadableContent.Place.parse(new String[] {"0", "0", null, "", "0"}) == null, "holed");

        ReadableContent.Contact who = ReadableContent.Contact.parse(new String[] {
                " Sample Person ", "p", "+1 (555) 010-0199", "e", "a@example.org", "p", "5550100"});
        check("Sample Person".equals(who.title()) && who.details.size() == 3, "a contact");
        check("Call +1 (555) 010-0199".equals(who.details.get(0).label())
                && "+15550100199".equals(who.details.get(0).target()), who.details.get(0).target());
        check("a@example.org".equals(who.details.get(1).target()), "the address as it is");
        check("{name=Sample Person, phone=+1 (555) 010-0199, email=a@example.org, secondary_phone=5550100}"
                .equals(who.extras().toString()), who.extras().toString());
        ReadableContent.Contact unnamed = ReadableContent.Contact.parse(new String[] {"", "p", "55501", "p", "55502",
                "p", "55503", "p", "55504"});
        check("Contact".equals(unnamed.title()) && unnamed.extras().size() == 3, "three numbers fill three slots");
        for (String[] bad : new String[][] {null, {"x"}, {"x", "p"}, {"x", "q", "5550100"}, {"x", "p", "*21#5550100"},
                {"x", "p", "555,0100"}, {"x", "p", "123"}, {"x", "e", "a@example.org?subject=x"}, {"x", "e", "a b@c.de"},
                {"x", "e", "a@b.de,c@d.de"}, {null, "p", "5550100"},
                {"x", "p", "55501", "p", "55502", "p", "55503", "p", "55504", "p", "55505", "p", "55506", "p", "55507",
                        "p", "55508", "p", "55509"}}) {
            check(ReadableContent.Contact.parse(bad) == null, "refused: " + java.util.Arrays.toString(bad));
        }
        check("Shared contact details.".equals(NativeWords.labelNative(NativeInbox.KIND_CONTACT, true)), "its line");

        ReadableContent.Poll poll = ReadableContent.Poll.parse(new String[] {"Which day?", "Friday", "Sunday"});
        check("Which day?".equals(poll.question) && poll.options.size() == 2 && "Sunday".equals(poll.options.get(1)),
                "a poll");
        check(ReadableContent.Poll.parse(new String[] {"Which day?"}) == null, "no options");
        check(ReadableContent.Poll.parse(new String[] {"", "Friday"}) == null, "no question");
        check(ReadableContent.Poll.parse(new String[] {"Which day?", null}) == null, "holed");
        String[] many = new String[ReadableContent.MAX_OPTIONS + 2];
        java.util.Arrays.fill(many, "x");
        check(ReadableContent.Poll.parse(many) == null, "too many options");

        check("Until t5\nfirst\n\nEarlier\nsecond".equals(
                ReadableContent.history(new String[] {"5", "first", "0", "second"}, at -> "t" + at)), "history");
        for (String[] bad : new String[][] {null, {}, {"5"}, {"x", "first"}, {"5", null}}) {
            check(ReadableContent.history(bad, at -> "t").isEmpty(), "no list");
        }

        // The line says where to look only while what came is not saved here.
        for (int kind : new int[] {NativeInbox.KIND_LOCATION, NativeInbox.KIND_LIVE_LOCATION, NativeInbox.KIND_POLL}) {
            NativeInbox.Message row = new NativeInbox.Message("m", "t", "s", "", 1, kind);
            check(row.display().endsWith("Open Messenger to see it."), row.display());
            row.shownHere = true;
            check(row.display().equals(NativeWords.labelNative(kind, true)), row.display());
        }
        NativeInbox.Message words = new NativeInbox.Message("m", "t", "s", "sample words", 1,
                NativeInbox.KIND_LOCATION);
        words.place = new String[] {"0", "0", "", "", "0"};
        check("Shared a location.\nsample words".equals(words.display()), words.display());
        NativeInbox.Message voted = new NativeInbox.Message("m", "t", "s", "", 1, NativeInbox.KIND_POLL);
        voted.pollText = new String[] {"Which day?", "Friday"};
        voted.earlier = 3;
        NativeInbox.Message copy = voted.with(null, null);
        check(copy.pollText == voted.pollText && copy.earlier == 3 && "Created a poll.".equals(copy.display()),
                "a copied row keeps what was read with it");
        NativeInbox.Message other = new NativeInbox.Message("m", "t", "s", "", 1, NativeInbox.KIND_VIEW_ONCE);
        other.shownHere = true;
        check(other.display().endsWith("Open Messenger to see it."), "only places and polls are ever shown");
        // A notification says the line once, as the reader gave it.
        check("Shared a location.".equals(NativeInbox.Message.noticeText(NativeInbox.KIND_LOCATION,
                "Shared a location.")), "no line in front of the line");
        check("📷 Photo · sample".equals(NativeInbox.Message.noticeText(NativeInbox.KIND_IMAGE, "sample")), "caption");
        check("Created a poll. Open Messenger to see it.".equals(
                NativeInbox.Message.noticeText(NativeInbox.KIND_POLL, null)), "no body");
        check("sample".equals(NativeInbox.Message.noticeText(NativeInbox.KIND_TEXT, "sample")), "text");
        System.out.println("PASS " + checks + " readable content assertions.");
    }
}
