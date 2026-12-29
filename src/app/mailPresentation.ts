/** Compact display only; never modify the original date or mailbox identity. */
export function compactMailDate(date:string,group:string):string{
  const match=date.match(/^(\d{1,2}\.\d{1,2}\.\d{4}),?\s+(\d{1,2}:\d{2})(?::\d{2})?$/);
  if(!match)return date;
  if(group==="Сегодня"||group==="Вчера")return match[2];
  return match[1].slice(0,-5);
}
export function managerLabelIsRedundant(manager:string|undefined,folderLeaf:string|undefined,searching:boolean):boolean{
  const norm=(value:string)=>value.trim().toLowerCase().replace(/\s+/g," ");
  return !searching&&!!manager&&!!folderLeaf&&norm(manager)===norm(folderLeaf);
}
