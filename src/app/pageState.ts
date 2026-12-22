// Replay committed deltas over a page snapshot taken before the IPC response.
export type Delta<T> = (rows:T[])=>T[];

export function mergePage<T>(current:T[],snap:T[],key:(item:T)=>string,deltas:Delta<T>[]){
  const merged=new Map(current.map(item=>[key(item),item]));
  for(const item of snap)if(!merged.has(key(item)))merged.set(key(item),item);
  return deltas.reduce((items,apply)=>apply(items),Array.from(merged.values()));
}

export function patchRow<T>(rows:T[],row:T,key:(item:T)=>string,revision:(item:T)=>number,include:boolean|null){
  const id=key(row);
  const index=rows.findIndex(item=>key(item)===id);
  if(index<0)return include?[row,...rows]:rows;
  if(revision(rows[index])>=revision(row))return rows;
  if(include===false)return rows.filter((_,i)=>i!==index);
  const next=rows.slice();
  next[index]=row;
  return next;
}

export type ArrivalPayload = {
  origin?: string;
  local_id?: number;
  revision?: number;
};

/**
 * Only a live IMAP arrival that is new to the rendered page may be highlighted.
 * MOVE updates, flag changes, baseline loads, search and pagination never qualify.
 */
export function isFreshArrival(
  payload: ArrivalPayload,
  context: { previousRevision: number; visible: boolean },
): boolean {
  return (
    payload.origin === "live-arrival" &&
    context.visible &&
    typeof payload.local_id === "number" &&
    payload.local_id > 0 &&
    typeof payload.revision === "number" &&
    payload.revision > context.previousRevision
  );
}


/** Preserve React state identity when a refreshed counter snapshot is unchanged. */
export function retainEqualCounters(previous:Record<string,number>, next:Record<string,number>):Record<string,number>{
  const keys=Object.keys(next);
  return Object.keys(previous).length===keys.length&&keys.every(key=>Object.hasOwn(previous,key)&&previous[key]===next[key])?previous:next;
}
