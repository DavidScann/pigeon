package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/** Exercises the production getView implementation against host view state doubles. */
public final class NativeChatAdaptersTest {
    private static final Context CONTEXT=new Context();
    private static final NativeChatAdapters.Style STYLE=new NativeChatAdapters.Style(){
        public int dp(float value){return Math.round(value);}
        public TextView text(String value,float size,int color,boolean bold){TextView view=new TextView(CONTEXT);view.setText(value);view.setTextSize(size);view.setTextColor(color);view.setTypeface(Typeface.create("sans-serif",bold?Typeface.BOLD:Typeface.NORMAL));return view;}
        public Drawable rounded(int color,int stroke,int radius){return new Drawable(color,radius);}
    };
    static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
    static JSONObject chat(long id,String title,int unread,String draft)throws Exception{
        return new JSONObject().put("id",id).put("title",title).put("initials",title.substring(0,1)).put("color",id).put("unread_count",unread).put("draft",draft).put("preview","preview "+title);
    }
    static JSONObject message(long id,String body,boolean outgoing,boolean reacted)throws Exception{
        JSONArray reactions=new JSONArray();if(reacted)reactions.put(new JSONObject().put("emoji","❤").put("count",2));
        return new JSONObject().put("id",id).put("body",body).put("outgoing",outgoing).put("reactions",reactions);
    }
    static TextView label(View view,int group,int child){return (TextView)((ViewGroup)((ViewGroup)view).getChildAt(group)).getChildAt(child);}
    static void chatsReuseAndActions()throws Exception{
        List<String> events=new ArrayList<>();
        NativeChatAdapters.Chats adapter=new NativeChatAdapters.Chats(CONTEXT,STYLE,new NativeChatAdapters.ChatActions(){
            public void open(long id){events.add("open:"+id);}public void more(String cursor){events.add("more:"+cursor);}public void first(){events.add("first");}
        });
        JSONObject first=chat(10,"Alpha",3,"draft"),second=chat(20,"Beta",0,"");
        JSONObject state=new JSONObject().put("threads",new JSONArray().put(first).put(second)).put("threads_cursor","page-a").put("threads_paged",true);
        String unchanged=state.toString();adapter.submit(state,new JSONArray().put(10).put(20));
        check(adapter.hasStableIds() && adapter.getViewTypeCount()==2 && adapter.getCount()==4,"stable domain IDs and bounded control rows");
        check(adapter.getItemId(0)==10 && adapter.getItemId(1)==20 && adapter.getItemId(2)<0,"positive IDs separated from control IDs");
        View row=adapter.getView(0,null,null);ViewGroup root=(ViewGroup)row;View avatar=root.getChildAt(0),labels=root.getChildAt(1),unread=root.getChildAt(2);
        TextView title=label(row,1,0),preview=label(row,1,1);
        check(title.getText().equals("Alpha") && title.getTypeface().getStyle()==Typeface.BOLD,"unread title style");
        check(preview.getText().equals("Draft: draft") && unread.getVisibility()==View.VISIBLE,"unread and draft binding");
        check(row.getContentDescription().equals("Open chat Alpha. 3 unread messages. Draft: draft"),"unread count and visible draft text announced");row.performClick();
        View rebound=adapter.getView(1,row,null);
        check(rebound==row && root.getChildAt(0)==avatar && root.getChildAt(1)==labels && root.getChildAt(2)==unread,"chat row and fixed children recycled");
        check(title.getText().equals("Beta") && title.getTypeface().getStyle()==Typeface.NORMAL,"read title clears prior bold state");
        check(preview.getText().equals("preview Beta") && unread.getVisibility()==View.GONE,"prior draft and unread state cleared");
        check(row.getContentDescription().equals("Open chat Beta. preview Beta"),"recycled description uses current preview and clears prior draft/unread content");row.performClick();
        check(events.get(0).equals("open:10") && events.get(1).equals("open:20"),"recycled click targets stable current ID");
        View more=adapter.getView(2,null,null);more.performClick();long moreId=adapter.getItemId(2);
        state.put("threads_cursor","page-b");adapter.submit(state,new JSONArray().put(20).put(10));
        check(adapter.getItemId(0)==20 && adapter.positionOfId(10)==1 && adapter.getItemId(2)==moreId,"reordering preserves stable identity");
        check(adapter.getView(2,more,null)==more,"paging control recycled");more.performClick();
        check(events.get(2).equals("more:page-a") && events.get(3).equals("more:page-b"),"recycled control uses current cursor");
        View firstControl=adapter.getView(3,more,null);firstControl.performClick();check(events.get(4).equals("first"),"control action type rebound");
        View active=adapter.getView(0,row,null);
        View paging=adapter.getView(2,null,null);
        adapter.showSearchStatus(false);
        active.performClick();paging.performClick();firstControl.performClick();
        check(events.size()==5,"old page actions ignored before rebinding");
        View status=adapter.getView(0,firstControl,null);
        check(adapter.getCount()==1 && !adapter.isEnabled(0) && !status.isClickable(),"search hides stale controls");
        check("Searching…".equals(status.getContentDescription()),"pending search is distinct from empty results");
        adapter.showSearchStatus(true);
        status=adapter.getView(0,status,null);
        check(!adapter.isEnabled(0) && "Search unavailable".equals(((TextView)status).getText()),"failed search ends pending state");
        adapter.submit(state,new JSONArray().put(10));
        active.performClick();paging.performClick();
        check(events.size()==5,"previous page remains obsolete after search resolves");
        adapter.getView(0,active,null).performClick();adapter.getView(1,paging,null).performClick();
        check(events.size()==7 && events.get(5).equals("open:10") && events.get(6).equals("more:page-b"),"fresh rows work after reuse");
        View firstPage=adapter.getView(2,null,null);
        adapter.setNavigating(true);
        active.performClick();paging.performClick();firstPage.performClick();
        check(!adapter.acceptsInput() && events.size()==7,"pending selection blocks edits and retained actions");
        check(!adapter.isEnabled(0) && !adapter.isEnabled(1) && !adapter.isEnabled(2),"pending rows disabled");
        View blocked=adapter.getView(0,null,null);
        check(!blocked.isClickable() && !adapter.getView(1,null,null).isEnabled(),"new bindings disabled while opening");
        adapter.setNavigating(false);
        blocked.performClick();active.performClick();paging.performClick();firstPage.performClick();
        check(adapter.acceptsInput() && events.size()==7,"failure restores input without reviving old bindings");
        adapter.getView(0,active,null).performClick();adapter.getView(1,paging,null).performClick();adapter.getView(2,firstPage,null).performClick();
        check(events.size()==10 && events.get(9).equals("first"),"rebound rows work after failed navigation");
        adapter.retire();adapter.setNavigating(false);
        active.performClick();paging.performClick();firstPage.performClick();
        check(!adapter.acceptsInput() && events.size()==10,"detachment permanently suppresses retained actions");
        JSONObject page=new JSONObject().put("threads_query","alpha");
        check(NativeChatAdapters.Chats.matchesPage(page,"alpha",null),"matching first page");
        check(!NativeChatAdapters.Chats.matchesPage(page,"beta",null) && !NativeChatAdapters.Chats.matchesPage(page,"alpha","c"),"wrong query or missing page refused");
        page.put("threads_paged",true).put("threads_request_cursor","c");
        check(NativeChatAdapters.Chats.matchesPage(page,"alpha","c") && !NativeChatAdapters.Chats.matchesPage(page,"alpha","d")
            && !NativeChatAdapters.Chats.matchesPage(page,"alpha",null),"same-query pages cannot masquerade as one another");
        adapter.submit(new JSONObject().put("threads",new JSONArray()),new JSONArray());
        View empty=adapter.getView(0,firstControl,null);check(empty==firstControl && !adapter.isEnabled(0) && !empty.isEnabled() && !empty.isClickable(),"empty control clears active state");
        check(((TextView)empty).getText().equals("No local chats found") && ((TextView)empty).getTypeface().getStyle()==Typeface.NORMAL,"empty control clears caption/style");
        check(unchanged.equals(new JSONObject().put("threads",new JSONArray().put(first).put(second)).put("threads_cursor","page-a").put("threads_paged",true).toString()),"adapter did not mutate source data");
        System.out.println("PASS recycled chat rows, fixed children, unread/draft reset, stable IDs, control cursor and listener rebinding");
    }
    static void messagesReuseAndActions()throws Exception{
        List<String> events=new ArrayList<>();
        NativeChatAdapters.Messages adapter=new NativeChatAdapters.Messages(CONTEXT,STYLE,new NativeChatAdapters.MessageActions(){
            public void reaction(long t,long m){events.add("react:"+t+":"+m);}public void older(long t,String c){events.add("older:"+t+":"+c);}public void latest(long t){events.add("latest:"+t);}
        });
        JSONArray page=new JSONArray().put(message(100,"sent",true,true)).put(message(200,"received",false,false));String unchanged=page.toString();
        adapter.submit(1,page,"older-a",true);check(adapter.getCount()==4 && adapter.firstMessageId()==100 && adapter.lastMessageId()==200,"current page only and message IDs");
        View row=adapter.getView(2,null,null);ViewGroup root=(ViewGroup)row,column=(ViewGroup)root.getChildAt(0);TextView bubble=(TextView)column.getChildAt(0),reaction=(TextView)column.getChildAt(1),status=(TextView)column.getChildAt(2);
        check(((LinearLayout)root).getGravity()==Gravity.RIGHT && bubble.getCurrentTextColor()==Color.WHITE,"outgoing direction/style");
        check(reaction.getVisibility()==View.VISIBLE && reaction.getText().equals("❤ 2  ") && status.getVisibility()==View.VISIBLE,"outgoing reaction and status");
        check(bubble.isTextSelectable(),"text selection retained");bubble.performLongClick();
        check(adapter.getView(3,row,null)==row && root.getChildAt(0)==column && column.getChildAt(0)==bubble && column.getChildCount()==3,"message row and fixed children recycled");
        check(((LinearLayout)root).getGravity()==Gravity.LEFT && bubble.getCurrentTextColor()==Color.rgb(17,17,17),"incoming direction/style replaces outgoing state");
        check(reaction.getText().length()==0 && reaction.getVisibility()==View.GONE && status.getVisibility()==View.GONE,"reactions/status cleared on incoming bind");
        check(bubble.getText().equals("received") && bubble.getContentDescription().equals("received"),"message and accessibility content rebound");bubble.performLongClick();
        check(events.get(0).equals("react:1:100") && events.get(1).equals("react:1:200"),"recycled reaction targets current message");
        View older=adapter.getView(0,null,null);older.performClick();
        adapter.submit(2,new JSONArray().put(message(300,"other thread",true,false)),"older-b",true);
        check(adapter.positionOfId(100)==-1 && adapter.getCount()==3 && adapter.positionOfId(300)==2,"page replacement releases prior rows");
        check(adapter.getView(2,row,null)==row,"cross-thread row reuse");bubble.performLongClick();
        check(events.get(3).equals("react:2:300"),"cross-thread listener state reset");
        check(adapter.getView(0,older,null)==older,"older control reused");older.performClick();adapter.getView(1,older,null).performClick();
        check(events.get(2).equals("older:1:older-a") && events.get(4).equals("older:2:older-b") && events.get(5).equals("latest:2"),"paging actions bind current thread/cursor/kind");
        check(page.toString().equals(unchanged),"messages and reactions input immutable");
        adapter.submit(2,new JSONArray(),"null",false);check(adapter.getCount()==0 && adapter.firstMessageId()==0 && adapter.lastMessageId()==0,"empty page and null cursor clear all rows");
        System.out.println("PASS recycled message direction/reactions/status/text selection, stable message IDs and cross-thread action state");
    }
    public static void main(String[] args)throws Exception{chatsReuseAndActions();messagesReuseAndActions();}
}
