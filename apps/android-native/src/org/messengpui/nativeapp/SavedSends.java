package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/** How {@link LaterSends} writes texts that have not arrived. */
final class SavedSends {
    /** What the file takes, with room to spare. */
    private static final int MAX_CHARS = 20_000;

    private SavedSends() { }

    /** Empty for none. What does not fit any more is left out, the newest first. */
    static String encode(List<NativeSendFlow.Saved> texts) {
        JSONArray all = new JSONArray();
        int size = 0;
        try {
            for (NativeSendFlow.Saved text : texts) {
                size += text.words.length() + 200;
                if (size > MAX_CHARS && all.length() > 0) break;
                all.put(new JSONObject().put("t", text.thread).put("w", text.words).put("r", text.reply)
                        .put("k", text.kind.name()).put("at", text.sentAtMs).put("id", text.id).put("size", text.heldSize)
                        .put("m", Mentions.encode(text.mentions)).put("failed", text.failed).put("unsure", text.unsure));
            }
        } catch (org.json.JSONException impossible) { return ""; }
        return all.length() == 0 ? "" : all.toString();
    }

    static List<NativeSendFlow.Saved> decode(String saved) {
        List<NativeSendFlow.Saved> texts = new ArrayList<>();
        if (saved == null || saved.isEmpty()) return texts;
        try {
            JSONArray all = new JSONArray(saved);
            for (int i = 0; i < all.length(); i++) {
                JSONObject one = all.getJSONObject(i);
                NativeSendFlow.Saved text = new NativeSendFlow.Saved();
                text.thread = one.getString("t");
                text.words = one.getString("w");
                text.reply = one.isNull("r") ? null : one.optString("r");
                text.kind = NativeSendFlow.Kind.valueOf(one.getString("k"));
                text.sentAtMs = one.getLong("at");
                text.id = one.getLong("id");
                text.heldSize = one.optInt("size");
                text.mentions = Mentions.decode(one.optString("m"), text.words);
                text.failed = one.optBoolean("failed");
                text.unsure = one.optBoolean("unsure");
                texts.add(text);
            }
        } catch (org.json.JSONException | IllegalArgumentException damaged) { /* What could be read goes. */ }
        return texts;
    }
}
