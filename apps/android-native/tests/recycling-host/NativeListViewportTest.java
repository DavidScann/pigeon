package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Exercises production viewport decisions under asynchronous/reversed delivery. */
public final class NativeListViewportTest {
    static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
    static final class Rows implements NativeListViewport.Rows {
        List<Long> ids=new ArrayList<>();List<Runnable> posted=new ArrayList<>();
        long anchor;int offset,selected=-1,top,ends;
        void ids(Long... values){ids=new ArrayList<>(Arrays.asList(values));}
        public long firstVisibleId(){return anchor;}
        public int firstVisibleTop(){return offset;}
        public int positionOfId(long id){return ids.indexOf(id);}
        public void post(Runnable action){posted.add(action);}
        public void select(int position,int top){selected=position;this.top=top;}
        public void end(){ends++;}
        void drain(){List<Runnable> actions=new ArrayList<>(posted);posted.clear();for(Runnable action:actions)action.run();}
    }
    public static void main(String[] ignored){
        NativeListViewport state=new NativeListViewport();Rows rows=new Rows();rows.ids(1L,2L,3L);
        state.update(rows,"chats:q:1",false,()->{});rows.drain();check(rows.selected==0,"first page starts at top");
        rows.anchor=2;rows.offset=-13;
        state.update(rows,"chats:q:1",false,()->rows.ids(3L,1L,2L));rows.drain();
        check(rows.selected==2 && rows.top==-13,"stable ID anchor survives same-page reorder");
        state.update(rows,"chats:q:2",false,()->rows.ids(41L,42L));rows.drain();check(rows.selected==0 && rows.top==0,"new page resets within bounded replacement");
        state.update(rows,"messages:latest",true,()->rows.ids(10L,11L));rows.drain();check(rows.ends==1,"opening latest follows end");
        rows.anchor=10;rows.offset=-7;state.update(rows,"messages:latest",false,()->{});rows.drain();check(rows.selected==0 && rows.top==-7 && rows.ends==1,"reaction preserves reading position");
        rows.selected=-1;state.update(rows,"messages:older",false,()->rows.ids(8L,9L));
        state.update(rows,"messages:latest",true,()->rows.ids(10L,11L,12L));
        rows.posted.get(1).run();rows.posted.get(0).run();rows.posted.clear();
        check(rows.selected==-1 && rows.ends==2,"obsolete older selection cannot override newer send");
        state.update(rows,"messages:older",false,()->rows.ids(8L,9L));state.cancel();rows.drain();check(rows.selected==-1,"user touch cancels posted selection");
        state.update(rows,"messages:older",false,()->{});state.clear();rows.drain();check(rows.selected==-1,"detached screen rejects pending post");
        rows.anchor=999;state.update(rows,"messages:older",false,()->rows.ids(8L,9L));rows.drain();check(rows.selected==0,"missing anchor falls back safely");
        System.out.println("PASS production viewport stable anchors/page replacement/send/reaction/reversed posts/touch/detach");
    }
}
