package org.messengpui.nativeapp;

/** Keeps viewport work tied to the current page and rejects obsolete posted selections. */
final class NativeListViewport {
    interface Rows {
        long firstVisibleId();
        int firstVisibleTop();
        int positionOfId(long id);
        void post(Runnable action);
        void select(int position,int top);
        void end();
    }
    private long generation;
    private String page;
    void clear(){generation++;page=null;}
    void cancel(){generation++;}
    void update(Rows rows,String nextPage,boolean followEnd,Runnable publish){
        final boolean same=nextPage.equals(page);
        final long anchor=rows.firstVisibleId();
        final int top=rows.firstVisibleTop();
        final long ticket=++generation;
        page=nextPage;
        publish.run();
        rows.post(()->{
            if(ticket!=generation)return;
            if(followEnd){rows.end();return;}
            int position=same?rows.positionOfId(anchor):-1;
            rows.select(position<0?0:position,position<0?0:top);
        });
    }
}
