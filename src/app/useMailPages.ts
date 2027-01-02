import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { Page } from "./mailPages";
import {mergePage,type Delta} from "./pageState";

export function useMailPages<T,C>(sourceKey:string, fetchPage:(cursor:C|null)=>Promise<Page<T,C>>, identity:(item:T)=>string) {
  const [items,setItems]=useState<T[]>([]);
  const [loading,setLoading]=useState(false);
  const [hasMore,setHasMore]=useState(true);
  const [error,setError]=useState<string|null>(null);
  const pending=useRef<Delta<T>[]|null>(null);
  const cursor=useRef<C|null>(null);
  const more=useRef(true);
  const source=useRef({fetchPage,identity});
  useLayoutEffect(()=>{source.current={fetchPage,identity};});

  const patch=useCallback((apply:Delta<T>)=>{
    pending.current?.push(apply);
    setItems(apply);
  },[]);

  const loadMore=useCallback(async()=>{
    if(pending.current||!more.current)return;
    const deltas:Delta<T>[]=[];
    pending.current=deltas;
    setLoading(true);
    setError(null);
    const {fetchPage,identity}=source.current;
    try {
      const page=await fetchPage(cursor.current);
      if(pending.current!==deltas)return;
      cursor.current=page.next_cursor;
      more.current=page.next_cursor!==null;
      setHasMore(more.current);
      setItems(previous=>mergePage(previous,page.items,identity,deltas));
    } catch(cause) {
      if(pending.current===deltas)setError(String(cause));
    } finally {
      if(pending.current===deltas){pending.current=null;setLoading(false);}
    }
  },[]);

  useLayoutEffect(()=>{
    cursor.current=null;
    more.current=true;
    setItems([]);
    setHasMore(true);
    void loadMore();
    return()=>{pending.current=null;};
  },[sourceKey,loadMore]);

  return {items,loading,hasMore,error,loadMore,patch};
}
