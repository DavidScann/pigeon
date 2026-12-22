package org.messengpui.nativeapp;

import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.Map;
import org.messengpui.nativeapp.NativeSendFlow.Kind;
import org.messengpui.nativeapp.ChatDrafts.Draft;
import org.messengpui.nativeapp.ChatDrafts.Slot;

public final class NativeChatDraftsTest {
    private static int checks;
    private static void check(boolean result, String name) {
        ++checks;
        if (!result) throw new AssertionError(name);
    }

    public static void main(String[] args) {
        ArrayDeque<Runnable> worker = new ArrayDeque<>(), main = new ArrayDeque<>();
        Map<String,String[]> disk = new HashMap<>();
        NativeChatDrafts.Files storage = (route,thread,text,id) -> {
            String key = route + ":" + thread;
            if (text == null) return disk.getOrDefault(key,new String[]{"", null, null});
            if ("storage failure".equals(text)) throw new IllegalArgumentException();
            disk.put(key,new String[]{text,id,null});
            return new String[0];
        };
        NativeChatDrafts original = new NativeChatDrafts("7", worker::add, main::add, storage);
        Slot slot = original.open(Kind.PLAIN, "thread");
        Draft value = new Draft("test",new NativeInboxCompose.Reply("original","someone","old content"));
        slot.write(value, ok -> check(!ok,"no update to disposed screen"));
        slot.close();
        check(disk.isEmpty() && worker.size() == 1,"no blocking IO in UI");
        NativeChatDrafts recreated = new NativeChatDrafts("7", worker::add, main::add, storage);
        Slot next = recreated.open(Kind.PLAIN, "thread");
        next.read(v -> check(value.same(v) && !v.quote.excerpt.equals("old content"),"save before reload, no saved excerpt"));
        while (!worker.isEmpty()) worker.remove().run();
        while (!main.isEmpty()) main.remove().run();
        Slot different = recreated.open(Kind.ENCRYPTED,"thread");
        different.read(v -> check(v.empty(),"separate route"));
        worker.remove().run();
        main.remove().run();
        Slot duplicate = recreated.open(Kind.PLAIN,"thread");
        check(!next.current() && duplicate.current() && different.current(),"take over only exact route");
        next.write(Draft.EMPTY, ok -> check(!ok,"stale write refused"));
        next.close();
        check(worker.isEmpty() && duplicate.current(),"old close cannot release new screen");
        NativeChatDrafts previewer = new NativeChatDrafts("7", worker::add, main::add, new NativeChatDrafts.Files() {
            public String[] update(int route,String id,String text,String quote) { throw new AssertionError("preview never writes"); }
            public String[] previews(int[] routes, String[] ids) {
                String[] values = new String[ids.length];
                for (int i = 0; i < ids.length; i++) values[i] = routes[i] + "/" + ids[i];
                return values;
            }
        });
        java.util.List<String> summaries = new java.util.ArrayList<>();
        previewer.preview(true, "one", summaries::add);
        previewer.preview(false, "two", summaries::add);
        check(main.size()==1 && worker.isEmpty(), "adjacent row requests form one batch");
        main.remove().run();
        check(worker.size()==1 && main.isEmpty(), "one worker job");
        worker.remove().run();
        main.remove().run();
        check(summaries.equals(java.util.Arrays.asList("2/one","1/two")), "preview results keep their route and thread");
        previewer.preview(true, "one", summaries::add);
        check(summaries.size()==3 && worker.isEmpty() && main.isEmpty(), "cached row does not read again");
        previewer.invalidatePreviews();
        for (int i=0;i<80;i++) previewer.preview(false, "row"+i, summaries::add);
        main.remove().run();
        worker.remove().run();
        main.remove().run();
        check(summaries.size()==35 && summaries.get(3).equals("1/row48"), "preview work bounded to last 32 rows");
        previewer.preview(true, "after", summaries::add);
        main.remove().run();
        worker.remove().run();
        previewer.dispose();
        main.remove().run();
        check(summaries.size()==35 && duplicate.current(), "disposed screen ignores results and never takes editor ownership");
        duplicate.write(new Draft("storage failure",null), ok -> check(!ok,"report failed writes"));
        worker.remove().run();
        main.remove().run();
        java.util.List<Boolean> swaps = new java.util.ArrayList<>();
        Runnable settle = () -> { while (!main.isEmpty() || !worker.isEmpty()) (main.isEmpty() ? worker : main).remove().run(); };
        settle.run();
        String[] before = disk.get("1:thread");
        NativeChatDrafts outside = new NativeChatDrafts("7", worker::add, main::add, storage);
        outside.swap(Kind.PLAIN, "thread", before[0], "outside", swaps::add);
        settle.run();
        check(!swaps.remove(0) && disk.get("1:thread") == before, "a chat on screen keeps its text");
        outside.swap(Kind.PLAIN, "away", "", "typed", swaps::add);
        settle.run();
        check(swaps.remove(0) && disk.get("1:away")[0].equals("typed"), "saved for a closed chat");
        outside.swap(Kind.PLAIN, "away", "", "second", swaps::add);
        outside.swap(Kind.PLAIN, "away", "typed too", "", swaps::add);
        settle.run();
        check(!swaps.remove(0) && !swaps.remove(0) && disk.get("1:away")[0].equals("typed"), "other text stays");
        outside.swap(Kind.PLAIN, "away", "typed", "", swaps::add);
        settle.run();
        check(swaps.remove(0) && disk.remove("1:away")[0].isEmpty(), "the same text is removed");
        disk.put("2:quoted", new String[]{"", "message", null});
        outside.swap(Kind.ENCRYPTED, "quoted", "", "typed", swaps::add);
        outside.swap(Kind.READ_ONLY, "none", "", "typed", swaps::add);
        outside.swap(Kind.PLAIN, "none", "", "storage failure", swaps::add);
        settle.run();
        check(!swaps.remove(0) && !swaps.remove(0) && !swaps.remove(0) && disk.remove("2:quoted")[1] != null,
                "a quote, a read-only chat and a failed write change nothing");
        duplicate.write(Draft.EMPTY, ok -> check(!ok,"no successful stale erase callback"));
        worker.remove().run();
        outside.swap(Kind.PLAIN, "late", "", "typed", swaps::add);
        different.write(value, ok -> check(!ok,"old work cannot revive draft"));
        NativeChatDrafts.signingOut();
        check(!different.current() && !duplicate.current() && !original.open(Kind.PLAIN, "thread").current(),
                "sign-out closes every old handle");
        settle.run();
        check(!swaps.remove(0) && disk.size() == 1 && disk.get("1:thread")[0].isEmpty(), "old jobs never run after sign-out");
        check(!new NativeChatDrafts("7", worker::add, main::add, storage).open(Kind.READ_ONLY, "thread").current(),
                "read-only chats have no draft");
        System.out.println("NativeChatDraftsTest passed " + checks + " checks");
    }
}
