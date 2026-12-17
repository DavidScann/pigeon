package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.json.JSONArray;
import org.json.JSONObject;

/** Recycles native rows from one already bounded SQLite page. Inputs remain read-only. */
final class NativeChatAdapters {
    private static final int BLUE=Color.rgb(8,102,255),INK=Color.rgb(17,17,17),MUTED=Color.rgb(106,109,113);
    private static final int DATA=0,CONTROL=1;
    private static final long EMPTY=-1,MORE=-2,FIRST=-3,OLDER=-4,LATEST=-5,SEARCHING=-6,SEARCH_FAILED=-7;
    interface Style {
        int dp(float value);
        TextView text(String value,float size,int color,boolean bold);
        Drawable rounded(int color,int stroke,int radius);
    }
    interface ChatActions {void open(long id);void more(String cursor);void first();}
    interface MessageActions {void reaction(long thread,long message);void older(long thread,String cursor);void latest(long thread);}
    private NativeChatAdapters() {}

    private static final class Item {
        final long id;
        final JSONObject data;
        final String cursor;
        Item(long id,JSONObject data,String cursor){this.id=id;this.data=data;this.cursor=cursor;}
    }
    private abstract static class PageAdapter extends BaseAdapter {
        final Context context;
        final Style style;
        final List<Item> items=new ArrayList<>();
        PageAdapter(Context context,Style style){this.context=context;this.style=style;}
        @Override public int getCount(){return items.size();}
        @Override public Object getItem(int position){return items.get(position).data;}
        @Override public long getItemId(int position){return items.get(position).id;}
        @Override public boolean hasStableIds(){return true;}
        @Override public int getViewTypeCount(){return 2;}
        @Override public int getItemViewType(int position){return items.get(position).data==null?CONTROL:DATA;}
        @Override public boolean areAllItemsEnabled(){return false;}
        @Override public boolean isEnabled(int position){
            long id=items.get(position).id;
            return id!=EMPTY && id!=SEARCHING && id!=SEARCH_FAILED;
        }
        public int positionOfId(long id){for(int i=0;i<items.size();i++)if(items.get(i).id==id)return i;return -1;}
        static String cursor(String value){return value==null || value.equals("null")?"":value;}
        static void root(View view){view.setLayoutParams(new AbsListView.LayoutParams(-1,-2));}
    }
    static final class Chats extends PageAdapter {
        private final ChatActions actions;
        Chats(Context context,Style style,ChatActions actions){super(context,style);this.actions=actions;}
        // A detached row can still receive a click before ListView rebinds its children.
        private long generation;
        private boolean navigating,retired;
        boolean acceptsInput(){return !retired && !navigating;}
        void setNavigating(boolean pending){
            if(retired || navigating==pending)return;
            navigating=pending;
            generation++;
            notifyDataSetChanged();
        }
        void retire(){retired=true;generation++;}
        @Override public boolean isEnabled(int position){return acceptsInput() && super.isEnabled(position);}
        // The coordinator delivers its latest projection, which can belong to a later request.
        static boolean matchesPage(JSONObject state,String query,String cursor){
            if(state==null || !query.equals(state.opt("threads_query")))return false;
            if(cursor==null)return !state.optBoolean("threads_paged");
            return state.optBoolean("threads_paged") && cursor.equals(state.opt("threads_request_cursor"));
        }
        void showSearchStatus(boolean failed){
            generation++;
            items.clear();
            items.add(new Item(failed?SEARCH_FAILED:SEARCHING,null,""));
            notifyDataSetChanged();
        }
        void submit(JSONObject state,JSONArray visibleIds){
            generation++;
            items.clear();
            Map<Long,JSONObject> page=new HashMap<>();
            JSONArray source=state==null?null:state.optJSONArray("threads");
            if(source!=null)for(int i=0;i<source.length();i++){
                JSONObject thread=source.optJSONObject(i);
                if(thread!=null && thread.optLong("id")>0)page.put(thread.optLong("id"),thread);
            }
            if(visibleIds!=null)for(int i=0;i<visibleIds.length();i++){
                long id=visibleIds.optLong(i);JSONObject thread=page.get(id);
                if(thread!=null)items.add(new Item(id,thread,""));
            }
            if(items.isEmpty())items.add(new Item(EMPTY,null,""));
            String next=cursor(state==null?null:state.optString("threads_cursor",""));
            if(!next.isEmpty())items.add(new Item(MORE,null,next));
            if(state!=null && state.optBoolean("threads_paged"))items.add(new Item(FIRST,null,""));
            notifyDataSetChanged();
        }
        @Override public View getView(int position,View convertView,ViewGroup parent){
            Item item=items.get(position);
            if(item.data==null)return control(item,convertView);
            ChatHolder holder=convertView!=null && convertView.getTag() instanceof ChatHolder?(ChatHolder)convertView.getTag():new ChatHolder();
            holder.bind(item);return holder.row;
        }
        private View control(Item item,View recycled){
            ChatControl holder=recycled!=null && recycled.getTag() instanceof ChatControl?(ChatControl)recycled.getTag():new ChatControl();
            holder.id=item.id;holder.cursor=item.cursor;holder.bound=generation;
            boolean empty=item.id!=MORE && item.id!=FIRST;
            String label=item.id==SEARCHING?"Searching…":item.id==SEARCH_FAILED?"Search unavailable":"No local chats found";
            holder.view.setText(empty?label:item.id==MORE?"More chats":"First chats");
            holder.view.setTextColor(empty?MUTED:BLUE);
            holder.view.setTypeface(Typeface.create("sans-serif",empty?Typeface.NORMAL:Typeface.BOLD));
            holder.view.setPadding(style.dp(20),style.dp(empty?30:16),style.dp(20),style.dp(empty?30:16));
            holder.view.setContentDescription(empty?label:item.id==MORE?"Load next page of local chats":"Load first page of local chats");
            boolean enabled=!empty && acceptsInput();
            holder.view.setEnabled(enabled);holder.view.setClickable(enabled);
            holder.view.setVisibility(View.VISIBLE);holder.view.setOnLongClickListener(null);
            return holder.view;
        }
        private final class ChatControl {
            final TextView view=style.text("",40,BLUE,true);
            long id,bound;String cursor;
            ChatControl(){root(view);view.setTag(this);view.setOnClickListener(v->{
                if(bound!=generation || !acceptsInput())return;
                if(id==MORE)actions.more(cursor);else if(id==FIRST)actions.first();
            });}
        }
        private final class ChatHolder {
            final LinearLayout row=new LinearLayout(context);
            final TextView avatar=style.text("",42,INK,true),title=style.text("",45,INK,false),preview=style.text("",35,MUTED,false),unread=style.text("●",32,BLUE,false);
            long id,bound;
            ChatHolder(){
                root(row);row.setTag(this);row.setGravity(Gravity.CENTER_VERTICAL);row.setPadding(style.dp(18),style.dp(12),style.dp(18),style.dp(12));
                avatar.setGravity(Gravity.CENTER);row.addView(avatar,new LinearLayout.LayoutParams(style.dp(58),style.dp(58)));
                LinearLayout labels=new LinearLayout(context);labels.setOrientation(LinearLayout.VERTICAL);labels.setPadding(style.dp(14),0,style.dp(8),0);
                labels.addView(title);preview.setMaxLines(1);preview.setEllipsize(TextUtils.TruncateAt.END);labels.addView(preview);
                row.addView(labels,new LinearLayout.LayoutParams(0,-2,1));row.addView(unread);
                row.setOnClickListener(v->{if(bound==generation && acceptsInput())actions.open(id);});
            }
            void bind(Item item){
                bound=generation;
                JSONObject thread=item.data;id=item.id;boolean hasUnread=thread.optInt("unread_count")>0;
                avatar.setText(thread.optString("initials"));avatar.setBackground(style.rounded((int)(0xff000000L|thread.optLong("color")),0,style.dp(30)));
                title.setText(thread.optString("title"));title.setTypeface(Typeface.create("sans-serif",hasUnread?Typeface.BOLD:Typeface.NORMAL));
                String draft=thread.optString("draft"),summary=thread.optString("preview","");
                // Compatibility projections may have only their selected message page.
                if(!thread.has("preview")){JSONArray messages=thread.optJSONArray("messages");JSONObject last=messages==null?null:messages.optJSONObject(messages.length()-1);summary=last==null?"":last.optString("body");}
                String previewText=draft.isEmpty()?summary:"Draft: "+draft;
                preview.setText(previewText);
                unread.setVisibility(hasUnread?View.VISIBLE:View.GONE);unread.setText("●");
                StringBuilder description=new StringBuilder("Open chat ").append(thread.optString("title"));
                if(hasUnread){int count=thread.optInt("unread_count");description.append(". ").append(count).append(count==1?" unread message":" unread messages");}
                if(!previewText.isEmpty())description.append(". ").append(previewText);
                row.setContentDescription(description.toString());row.setEnabled(acceptsInput());row.setClickable(acceptsInput());row.setVisibility(View.VISIBLE);
                row.setOnLongClickListener(null);
            }
        }
    }
    static final class Messages extends PageAdapter {
        private final MessageActions actions;
        private long thread;
        Messages(Context context,Style style,MessageActions actions){super(context,style);this.actions=actions;}
        void submit(long thread,JSONArray messages,String nextCursor,boolean paged){
            this.thread=thread;items.clear();String next=cursor(nextCursor);
            if(!next.isEmpty())items.add(new Item(OLDER,null,next));
            if(paged)items.add(new Item(LATEST,null,""));
            if(messages!=null)for(int i=0;i<messages.length();i++){
                JSONObject message=messages.optJSONObject(i);
                if(message!=null && message.optLong("id")>0)items.add(new Item(message.optLong("id"),message,""));
            }
            notifyDataSetChanged();
        }
        long firstMessageId(){for(Item item:items)if(item.data!=null)return item.id;return 0;}
        long lastMessageId(){for(int i=items.size()-1;i>=0;i--)if(items.get(i).data!=null)return items.get(i).id;return 0;}
        @Override public View getView(int position,View convertView,ViewGroup parent){
            Item item=items.get(position);
            if(item.data==null)return control(item,convertView);
            MessageHolder holder=convertView!=null && convertView.getTag() instanceof MessageHolder?(MessageHolder)convertView.getTag():new MessageHolder();
            holder.bind(item);return holder.row;
        }
        private View control(Item item,View recycled){
            MessageControl holder=recycled!=null && recycled.getTag() instanceof MessageControl?(MessageControl)recycled.getTag():new MessageControl();
            holder.id=item.id;holder.cursor=item.cursor;holder.thread=thread;
            holder.view.setText(item.id==OLDER?"Older messages":"Latest messages");
            holder.view.setContentDescription(item.id==OLDER?"Load older local messages":"Load latest local messages");
            holder.view.setEnabled(true);holder.view.setClickable(true);holder.view.setVisibility(View.VISIBLE);holder.view.setOnLongClickListener(null);
            return holder.view;
        }
        private final class MessageControl {
            final TextView view=style.text("",38,BLUE,true);
            long id,thread;String cursor;
            MessageControl(){root(view);view.setTag(this);view.setPadding(style.dp(8),style.dp(8),style.dp(8),style.dp(16));view.setOnClickListener(v->{if(id==OLDER)actions.older(thread,cursor);else if(id==LATEST)actions.latest(thread);});}
        }
        private final class MessageHolder {
            final LinearLayout row=new LinearLayout(context),column=new LinearLayout(context);
            final TextView bubble=style.text("",40,INK,false),reactions=style.text("",32,MUTED,false),status=style.text("Saved on this device",26,MUTED,false);
            long threadId,messageId;
            MessageHolder(){
                root(row);row.setTag(this);row.setPadding(0,0,0,style.dp(10));column.setOrientation(LinearLayout.VERTICAL);
                bubble.setTextIsSelectable(true);bubble.setPadding(style.dp(14),style.dp(10),style.dp(14),style.dp(10));bubble.setMaxWidth(style.dp(300));
                bubble.setOnLongClickListener(v->{actions.reaction(threadId,messageId);return true;});
                column.addView(bubble);column.addView(reactions);column.addView(status);row.addView(column,new LinearLayout.LayoutParams(-2,-2));
            }
            void bind(Item item){
                JSONObject message=item.data;threadId=thread;messageId=item.id;boolean outgoing=message.optBoolean("outgoing");
                row.setGravity(outgoing?Gravity.RIGHT:Gravity.LEFT);bubble.setText(message.optString("body"));bubble.setTextColor(outgoing?Color.WHITE:INK);
                bubble.setBackground(style.rounded(outgoing?BLUE:Color.rgb(239,240,242),0,style.dp(20)));
                StringBuilder text=new StringBuilder();JSONArray values=message.optJSONArray("reactions");
                if(values!=null)for(int i=0;i<values.length();i++){JSONObject value=values.optJSONObject(i);if(value!=null)text.append(value.optString("emoji")).append(" ").append(value.optInt("count")).append("  ");}
                reactions.setText(text.toString());reactions.setVisibility(text.length()>0?View.VISIBLE:View.GONE);
                status.setText("Saved on this device");status.setVisibility(outgoing?View.VISIBLE:View.GONE);
                bubble.setContentDescription(message.optString("body"));row.setContentDescription(message.optString("body"));
                row.setEnabled(true);row.setVisibility(View.VISIBLE);row.setOnClickListener(null);row.setOnLongClickListener(null);
            }
        }
    }
}
