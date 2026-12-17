package org.messengpui.nativeapp;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.HashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONObject;

/** Isolated native ListView runtime check; never opens the production app's data. */
public final class RecycledListRegressionActivity extends Activity {
    private final Handler main=new Handler(Looper.getMainLooper());
    private ListView list;
    private NativeChatAdapters.Chats chats;
    private NativeChatAdapters.Messages messages;
    private final NativeListViewport viewport=new NativeListViewport();
    private final Set<View> initial=new HashSet<>();
    private int texts,phase,chatTraversals,messageTraversals;
    private long opened,reactionThread,reactionMessage;
    private String more,older;
    private boolean first,latest,reusedChats,reusedMessages;
    private final NativeChatAdapters.Style style=new NativeChatAdapters.Style(){
        public int dp(float value){return Math.round(value*getResources().getDisplayMetrics().density);}
        public TextView text(String value,float size,int color,boolean bold){texts++;TextView view=new TextView(RecycledListRegressionActivity.this);view.setText(value);view.setTextSize(size/3f);view.setTextColor(color);view.setTypeface(Typeface.create("sans-serif",bold?Typeface.BOLD:Typeface.NORMAL));return view;}
        public Drawable rounded(int color,int stroke,int radius){GradientDrawable value=new GradientDrawable();value.setColor(color);value.setCornerRadius(radius);return value;}
    };
    @Override public void onCreate(Bundle state){super.onCreate(state);try{
        list=new ListView(this);list.setDivider(null);list.setDividerHeight(0);list.setItemsCanFocus(true);list.setBackgroundColor(Color.WHITE);setContentView(list);
        chats=new NativeChatAdapters.Chats(this,style,new NativeChatAdapters.ChatActions(){public void open(long id){opened=id;}public void more(String cursor){more=cursor;}public void first(){first=true;}});
        chats.submit(chatPage("cursor-a",false),ids(40));list.setAdapter(chats);main.postDelayed(this::step,250);
    }catch(Throwable error){done(error);}}
    private static JSONArray ids(int count){JSONArray a=new JSONArray();for(int i=1;i<=count;i++)a.put(i);return a;}
    private static JSONObject chatPage(String cursor,boolean paged)throws Exception{JSONArray a=new JSONArray();for(int i=1;i<=40;i++)a.put(new JSONObject().put("id",i).put("title","Runtime chat "+i).put("initials","R"+i).put("color",0xD9C3FC).put("unread_count",i%2).put("draft",i==12?"saved draft":"").put("preview","summary "+i));return new JSONObject().put("threads",a).put("threads_cursor",cursor).put("threads_paged",paged);}
    private static JSONArray messagePage()throws Exception{JSONArray a=new JSONArray();for(int i=1;i<=40;i++)a.put(new JSONObject().put("id",100+i).put("body","Runtime message "+i+" readable native row").put("outgoing",i%2==0).put("reactions",i%3==0?new JSONArray().put(new JSONObject().put("emoji","❤").put("count",1)):new JSONArray()));return a;}
    private void check(boolean condition,String message){if(!condition)throw new AssertionError(message);}
    private void remember(){for(int i=0;i<list.getChildCount();i++)initial.add(list.getChildAt(i));}
    private boolean reused(){for(int i=0;i<list.getChildCount();i++)if(initial.contains(list.getChildAt(i)))return true;return false;}
    private void step(){try{
        switch(phase++){
            case 0:
                check(chats.getCount()==41 && list.getChildCount()>0 && list.getChildCount()<40,"ListView materializes only visible chat rows");remember();list.setSelection(24);break;
            case 1:
                check(list.getFirstVisiblePosition()>0,"chat scroll advances");reusedChats=reused();
                if(!reusedChats && chatTraversals++<4){remember();list.setSelection(chatTraversals%2==0?24:5);phase--;break;}
                check(reusedChats,"ListView reuses a chat row instance across traversals");
                chats.submit(chatPage("cursor-b",true),new JSONArray().put(12));list.setSelection(0);break;
            case 2:
                check(chats.getItemId(0)==12 && list.getChildAt(0).performClick() && opened==12,"search row click targets rebound stable ID");
                View control=chats.getView(1,null,list);control.performClick();check("cursor-b".equals(more),"More uses current cursor");
                chats.getView(2,control,list).performClick();check(first,"First reuses control safely");
                initial.clear();texts=0;messages=new NativeChatAdapters.Messages(this,style,new NativeChatAdapters.MessageActions(){public void reaction(long thread,long message){reactionThread=thread;reactionMessage=message;}public void older(long thread,String cursor){older=cursor;}public void latest(long thread){latest=true;}});
                messages.submit(5,messagePage(),"older-a",true);list.setAdapter(messages);break;
            case 3:
                check(messages.getCount()==42 && list.getChildCount()>0 && list.getChildCount()<40,"ListView materializes only visible message rows");remember();list.setSelection(30);break;
            case 4:
                check(list.getFirstVisiblePosition()>0,"message scroll advances");reusedMessages=reused();
                if(!reusedMessages && messageTraversals++<4){remember();list.setSelection(messageTraversals%2==0?30:8);phase--;break;}
                check(reusedMessages,"ListView reuses a message row instance across traversals");
                int position=list.getFirstVisiblePosition();long id=messages.getItemId(position);View row=list.getChildAt(0);
                TextView bubble=(TextView)((LinearLayout)((LinearLayout)row).getChildAt(0)).getChildAt(0);bubble.performLongClick();check(reactionThread==5 && reactionMessage==id,"recycled long press targets current message");
                View controlRow=messages.getView(0,null,list);controlRow.performClick();check("older-a".equals(older),"Older current cursor");messages.getView(1,controlRow,list).performClick();check(latest,"Latest reused control");
                final JSONArray refreshed=messagePage();viewport.update(rows(),"page-a",false,()->messages.submit(5,refreshed,"older-a",true));break;
            case 5:
                list.setSelectionFromTop(12,-9);break;
            case 6:
                final long anchor=messages.getItemId(list.getFirstVisiblePosition());final int offset=list.getChildAt(0).getTop()-list.getPaddingTop();
                viewport.update(rows(),"page-a",false,()->{try{messages.submit(5,messagePage(),"older-a",true);}catch(Exception e){throw new RuntimeException(e);}});
                main.postDelayed(()->{try{check(messages.getItemId(list.getFirstVisiblePosition())==anchor,"same-page rebind preserves stable viewport");check(list.getChildAt(0).getTop()-list.getPaddingTop()==offset,"same-page rebind preserves pixel offset");done(null);}catch(Throwable e){done(e);}},200);return;
            default:throw new AssertionError("unexpected phase");
        }
        main.postDelayed(this::step,200);
    }catch(Throwable error){done(error);}}
    private NativeListViewport.Rows rows(){return new NativeListViewport.Rows(){
        public long firstVisibleId(){return messages.getItemId(list.getFirstVisiblePosition());}
        public int firstVisibleTop(){return list.getChildAt(0).getTop()-list.getPaddingTop();}
        public int positionOfId(long id){return messages.positionOfId(id);}
        public void post(Runnable action){list.post(action);}
        public void select(int position,int top){list.setSelectionFromTop(position,top);}
        public void end(){list.setSelection(messages.getCount()-1);}
    };}
    private void done(Throwable error){try{
        JSONObject result=new JSONObject().put("ok",error==null).put("chat_row_reused",reusedChats).put("message_row_reused",reusedMessages).put("phase",phase).put("error",error==null?JSONObject.NULL:error.toString());
        Files.write(new File(getFilesDir(),"recycling-result.json").toPath(),result.toString().getBytes(StandardCharsets.UTF_8));
        TextView status=new TextView(this);status.setText(error==null?"PASS native recycled list runtime":"FAIL "+error);status.setTextColor(error==null?Color.GREEN:Color.RED);setContentView(status);
    }catch(Exception failed){throw new RuntimeException(failed);}}
}
