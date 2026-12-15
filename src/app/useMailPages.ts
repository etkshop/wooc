import { useCallback, useEffect, useRef, useState } from "react";
import type { Page } from "./mailPages";

export function useMailPages<T,C>(sourceKey:string, fetchPage:(cursor:C|null)=>Promise<Page<T,C>>, identity:(item:T)=>string) {
  const [items,setItems]=useState<T[]>([]);
  const [loading,setLoading]=useState(false);
  const [hasMore,setHasMore]=useState(true);
  const [error,setError]=useState<string|null>(null);
  const loadedCount=useRef(0);
  loadedCount.current=items.length;
  const generation=useRef(0);
  const busy=useRef(false);
  const cursor=useRef<C|null>(null);
  const more=useRef(true);
  const fetchRef=useRef(fetchPage);
  const identityRef=useRef(identity);
  fetchRef.current=fetchPage;
  identityRef.current=identity;

  const loadMore=useCallback(async()=>{
    if(busy.current||!more.current)return;
    const token=generation.current;
    busy.current=true;
    setLoading(true);
    setError(null);
    try {
      const page=await fetchRef.current(cursor.current);
      if(token!==generation.current)return;
      cursor.current=page.next_cursor;
      more.current=page.next_cursor!==null;
      setHasMore(more.current);
      setItems(previous=>{
        const merged=new Map(previous.map(item=>[identityRef.current(item),item]));
        for(const item of page.items)merged.set(identityRef.current(item),item);
        return Array.from(merged.values());
      });
    } catch(cause) {
      if(token===generation.current)setError(String(cause));
    } finally {
      if(token===generation.current){busy.current=false;setLoading(false);}
    }
  },[]);

  // Refresh the loaded prefix atomically, retaining the current list while reading.
  const refresh=useCallback(async()=>{
    if(busy.current)return;
    const token=generation.current;
    busy.current=true;
    const target=Math.max(100,loadedCount.current);
    const fetch=fetchRef.current;
    const identity=identityRef.current;
    try{
      const merged=new Map<string,T>();
      let next:C|null=null;
      do{
        const page=await fetch(next);
        if(token!==generation.current)return;
        for(const item of page.items)merged.set(identity(item),item);
        next=page.next_cursor;
      }while(next!==null&&merged.size<target);
      cursor.current=next;
      more.current=next!==null;
      setHasMore(more.current);
      setItems(Array.from(merged.values()));
    }catch(cause){
      if(token===generation.current)console.error("Mail refresh failed",cause);
    }finally{
      if(token===generation.current)busy.current=false;
    }
  },[]);

  const reload=useCallback(()=>{
    generation.current++;
    busy.current=false;
    cursor.current=null;
    more.current=true;
    setItems([]);
    setHasMore(true);
    setError(null);
    void loadMore();
  },[loadMore]);

  useEffect(()=>{
    reload();
    return()=>{generation.current++;busy.current=false;};
  },[sourceKey,reload]);

  return {items,loading,hasMore,error,loadMore,reload,refresh};
}
