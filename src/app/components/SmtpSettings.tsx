"use client";
import {useEffect,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import type {ImapConfig} from "./ConnectModal";
type Config={host:string;port:number;login:string;security:"tls"|"starttls";sent_mode?:"server"|"client";sent_folder?:string;display_name?:string;signature?:string};
export default function SmtpSettings({account,folders}:{account:ImapConfig;folders:{name:string;attributes:string[]}[]}){
 const key="smtp:"+JSON.stringify([account.host,account.port,account.login]);
 const [config,setConfig]=useState<Config>({host:"",port:465,login:account.login,security:"tls"});
 const [password,setPassword]=useState("");
 const [ready,setReady]=useState(false);
 const [busy,setBusy]=useState(false);
 const [notice,setNotice]=useState("");
 const [error,setError]=useState("");
 useEffect(()=>{let active=true;setReady(false);setError("");setNotice("");setPassword("");void invoke<string|null>("load_setting",{key}).then(raw=>{if(active){setConfig(raw?JSON.parse(raw):{host:"",port:465,login:account.login,security:"tls"});setReady(true);}}).catch(e=>{if(active)setError(String(e));});return()=>{active=false;};},[key,account.login]);
 const valid=!!config.host.trim()&&!!config.login.trim()&&Number.isInteger(config.port)&&config.port>0&&config.port<=65535;
 const field="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-sm";
 const run=async(save:boolean)=>{setBusy(true);setError("");setNotice("");try{
 const secret=password||await invoke<string|null>("load_smtp_password",{accountKey:key})||(config.login===account.login?account.password:"");
 if(!secret)throw new Error("Введите пароль SMTP");
 await invoke("test_smtp_connection",{config,password:secret});
 if(save){await invoke("store_smtp_password",{accountKey:key,password:secret});await invoke("save_setting",{key,payload:JSON.stringify(config)});setPassword("");}
 setNotice(save?"Настройки сохранены":"Подключение успешно");
 }catch(e){setError(String(e));}finally{setBusy(false);}};
 return <details className="mt-3 border-t border-[var(--border)] pt-3"><summary className="cursor-pointer text-sm font-medium">Исходящая почта (SMTP)</summary>
 <fieldset disabled={!ready||busy} className="mt-3 grid grid-cols-2 gap-3 disabled:opacity-60">
 <label className="col-span-2 text-xs">SMTP-сервер<input className={field} value={config.host} onChange={e=>setConfig(c=>({...c,host:e.target.value}))} placeholder="smtp.example.com"/></label>
 <label className="text-xs">Шифрование<select className={field} value={config.security} onChange={e=>{const security=e.target.value as Config["security"];setConfig(c=>({...c,security,port:security==="tls"?465:587}));}}><option value="tls">TLS</option><option value="starttls">STARTTLS</option></select></label>
 <label className="text-xs">Порт<input type="number" min={1} max={65535} className={field} value={config.port} onChange={e=>setConfig(c=>({...c,port:Number(e.target.value)}))}/></label>
 <label className="col-span-2 text-xs">Логин<input className={field} value={config.login} onChange={e=>setConfig(c=>({...c,login:e.target.value}))}/></label>
 <label className="col-span-2 text-xs">Имя отправителя<input className={field} value={config.display_name??""} onChange={e=>setConfig(c=>({...c,display_name:e.target.value}))} placeholder="Шевченко Александр"/><span className="mt-1 block text-[var(--muted)]">{config.display_name?.trim()?config.display_name+" <"+config.login+">":config.login}</span></label>
 <label className="col-span-2 text-xs">Подпись письма<textarea rows={5} className={field+" resize-y"} value={config.signature??""} onChange={e=>setConfig(c=>({...c,signature:e.target.value}))} placeholder="С уважением, ..."/><span className="mt-1 block text-[var(--muted)]">Добавляется автоматически при отправке новых писем и ответов. Пустое поле отключает подпись.</span></label>
 <label className="col-span-2 text-xs">Пароль<input type="password" autoComplete="new-password" className={field} value={password} onChange={e=>setPassword(e.target.value)} placeholder="Сохранённый пароль или пароль IMAP"/></label>
 <label className="col-span-2 text-xs">Сохранение отправленных<select className={field} value={config.sent_mode??"server"} onChange={e=>setConfig(c=>({...c,sent_mode:e.target.value as "server"|"client"}))}><option value="server">Почтовый сервер сохраняет сам</option><option value="client">Сохраняет Barabachka (IMAP APPEND)</option></select></label>
 <label className="col-span-2 text-xs">Папка отправленных<select className={field} value={config.sent_folder??""} onChange={e=>setConfig(c=>({...c,sent_folder:e.target.value}))}><option value="">Автоматически (Sent)</option>{folders.filter(f=>!f.attributes.some(a=>/trash|junk|noselect/i.test(a))).map(f=><option key={f.name} value={f.name}>{f.name}</option>)}</select></label>
 <div className="col-span-2 flex flex-wrap gap-2"><button disabled={!valid||busy} onClick={()=>void run(false)} className="rounded border border-[var(--border)] px-3 py-2 text-xs">Проверить</button><button disabled={!valid||busy} onClick={()=>void run(true)} className="rounded bg-[var(--accent)] px-3 py-2 text-xs text-white">Проверить и сохранить</button></div>
 </fieldset>{busy&&<p className="mt-2 text-xs">Проверка SMTP…</p>}{notice&&<p role="status" className="mt-2 text-xs">{notice}</p>}{error&&<p role="alert" className="mt-2 text-xs text-red-500">{error}</p>}</details>;
}
