import { useCallback, useEffect, useRef, useState } from "react";
import type { Page } from "./mailPages";

export function useMailPages<T,C>(sourceKey:string, fetchPage:(cursor:C|null)=>Promise<Page<T,C>>, identity:(item:T)=>string) {
  const [items,setItems]=useState<T[]>([]);
  const [loading,setLoading]=useState(false);
  const [hasMore,setHasMore]=useState(true);
  const [error,setError]=useState<string|null>(null);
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

  return {items,loading,hasMore,error,loadMore,reload};
}
