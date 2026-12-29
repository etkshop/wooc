export type SourceWorkspace="crm"|"control"|"analytics"|"search";
export type MailOrigin={workspace:SourceWorkspace;key:string};
type MailIdentity={account?:string;remote?:{folder:string;validity:number;uid:number};id:number};
export function sourceMailKey(mail:MailIdentity):string{
 return mail.remote?JSON.stringify([mail.account,mail.remote.folder,mail.remote.validity,mail.remote.uid]):JSON.stringify(["local",mail.id]);
}
export function sourceWorkspace(flags:{search:boolean;crm:boolean;control:boolean;analytics:boolean}):SourceWorkspace|null{
 return flags.search?"search":flags.crm?"crm":flags.control?"control":flags.analytics?"analytics":null;
}
export function mailOrigin(workspace:SourceWorkspace|null,mail:MailIdentity):MailOrigin|null{
 return workspace?{workspace,key:sourceMailKey(mail)}:null;
}
export function originMatches(origin:MailOrigin|null,mail:MailIdentity|null|undefined):boolean{
 return !!origin&&!!mail&&origin.key===sourceMailKey(mail);
}
export const SOURCE_LABEL:Record<SourceWorkspace,string>={crm:"К клиенту",control:"К задачам и контролю",analytics:"К аналитике",search:"К результатам поиска"};
