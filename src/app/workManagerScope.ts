// IDs are stable when CRM display names change. Names are used only to
// migrate the initial single-user default; an empty scope never means all.
export const WORK_SCOPE_KEY="commercial-work-manager-ids";
export const PERSONAL_MANAGERS="mine-and-common";
export type WorkManager={id:number;name:string;active:boolean};
export function normalizeWorkManagerIds(value:unknown):number[]{
  if(!Array.isArray(value))return [];
  return [...new Set(value.filter((id):id is number=>typeof id==="number"&&Number.isSafeInteger(id)&&id>0))].sort((a,b)=>a-b);
}
export function activeWorkManagerIds(value:unknown,managers:WorkManager[]):number[]{
  const active=new Set(managers.filter(m=>m.active).map(m=>m.id));
  return normalizeWorkManagerIds(value).filter(id=>active.has(id));
}
export function initialWorkManagerIds(raw:string|null,managers:WorkManager[]):number[]{
  if(raw!==null){try{return activeWorkManagerIds(JSON.parse(raw),managers);}catch{return [];}}
  return normalizeWorkManagerIds(managers.filter(m=>m.active&&["шевченко","общие"].includes(m.name.trim().toLowerCase())).map(m=>m.id));
}
export function managerFilter(selection:string,ids:number[]){
  return {managerId:/^[1-9]\d*$/.test(selection)&&Number.isSafeInteger(Number(selection))?Number(selection):null,
    managerIds:selection===PERSONAL_MANAGERS?ids:selection===""||(/^[1-9]\d*$/.test(selection)&&Number.isSafeInteger(Number(selection)))?null:[]};
}
export function savedManagerFilter(raw:string|null):string{
  try{const parsed=raw===null?null:JSON.parse(raw);
    if(typeof parsed?.managerId==="string"&&(parsed.version===2||parsed.managerId))return parsed.managerId;
  }catch{}
  return PERSONAL_MANAGERS;
}
export type MailControlMarker={mailId:number;caseKey:string;title:string;level:string;count:number};
export function indexMailMarkers(markers:MailControlMarker[]):Record<number,MailControlMarker>{
  return Object.fromEntries(markers.filter(m=>Number.isSafeInteger(m.mailId)&&m.mailId>0&&m.caseKey&&m.count>0).map(m=>[m.mailId,m]));
}
