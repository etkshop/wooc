"use client";
import {useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import type {ImapConfig} from "./ConnectModal";
import SignatureSettings from "./SignatureSettings";
type Config={host:string;port:number;login:string;security:"tls"|"starttls";sent_mode?:"auto"|"server"|"client";sent_folder?:string;display_name?:string;signature?:string};
export default function SmtpSettings({account,folders,showSignatures=true,onDirtyChange,onRegisterSave}:{account:ImapConfig;folders:{name:string;attributes:string[]}[];showSignatures?:boolean;onDirtyChange?:(dirty:boolean)=>void;onRegisterSave?:(handler:(()=>Promise<boolean>)|null)=>void}){
 const key="smtp:"+JSON.stringify([account.host,account.port,account.login]);
 const [config,setConfig]=useState<Config>({host:"",port:465,login:account.login,security:"tls"});
 const [baseline,setBaseline]=useState(JSON.stringify({host:"",port:465,login:account.login,security:"tls"}));
 const [password,setPassword]=useState("");
 const [ready,setReady]=useState(false);
 const [busy,setBusy]=useState(false);
 const [notice,setNotice]=useState("");
 const [error,setError]=useState("");
 const dirty=ready&&(JSON.stringify(config)!==baseline||password.length>0);
  // The parent may recreate its callback on every render. Notify only when
  // dirty changes, and clear the registration only on actual unmount.
  const dirtyChangeRef = useRef(onDirtyChange);
  useEffect(() => { dirtyChangeRef.current = onDirtyChange; }, [onDirtyChange]);
  useEffect(() => { dirtyChangeRef.current?.(dirty); }, [dirty]);
  useEffect(() => () => dirtyChangeRef.current?.(false), []);
 useEffect(()=>{let active=true;setReady(false);setError("");setNotice("");setPassword("");void invoke<string|null>("load_setting",{key}).then(raw=>{if(active){const loaded:Config=raw?JSON.parse(raw):{host:"",port:465,login:account.login,security:"tls"};setConfig(loaded);setBaseline(JSON.stringify(loaded));setReady(true);}}).catch(e=>{if(active)setError(String(e));});return()=>{active=false;};},[key,account.login]);
 const valid=!!config.host.trim()&&!!config.login.trim()&&Number.isInteger(config.port)&&config.port>0&&config.port<=65535;
 const field="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-sm";
 const run=async(save:boolean):Promise<boolean>=>{setBusy(true);setError("");setNotice("");try{
 if(!valid)throw new Error("Проверьте параметры SMTP");
 const secret=password||await invoke<string|null>("load_smtp_password",{accountKey:key})||(config.login===account.login?account.password:"");
 if(!secret)throw new Error("Введите пароль SMTP");
 await invoke("test_smtp_connection",{config,password:secret});
 if(save){await invoke("store_smtp_password",{accountKey:key,password:secret});await invoke("save_setting",{key,payload:JSON.stringify(config)});setPassword("");setBaseline(JSON.stringify(config));}
 setNotice(save?"Настройки сохранены":"Подключение успешно");
 return true;
 }catch(e){setError(String(e));return false;}finally{setBusy(false);}};
 const runRef=useRef(run);runRef.current=run;
 const registerRef=useRef(onRegisterSave);registerRef.current=onRegisterSave;
 useEffect(()=>{const handler=()=>runRef.current(true);registerRef.current?.(handler);return()=>registerRef.current?.(null);},[]);
 return <details className="mt-3 border-t border-[var(--border)] pt-3"><summary className="cursor-pointer text-sm font-medium">Исходящая почта (SMTP){dirty&&<span className="ml-2 rounded-full bg-[var(--warning-bg)] px-2 py-0.5 text-[11px] text-[var(--warning)]">Не сохранено</span>}</summary>
 <fieldset disabled={!ready||busy} className="mt-3 grid grid-cols-2 gap-3 disabled:opacity-60">
 <label className="col-span-2 text-xs">SMTP-сервер<input className={field} value={config.host} onChange={e=>setConfig(c=>({...c,host:e.target.value}))} placeholder="smtp.example.com"/></label>
 <label className="text-xs">Шифрование<select className={field} value={config.security} onChange={e=>{const security=e.target.value as Config["security"];setConfig(c=>({...c,security,port:security==="tls"?465:587}));}}><option value="tls">TLS</option><option value="starttls">STARTTLS</option></select></label>
 <label className="text-xs">Порт<input type="number" min={1} max={65535} className={field} value={config.port} onChange={e=>setConfig(c=>({...c,port:Number(e.target.value)}))}/></label>
 <label className="col-span-2 text-xs">Логин<input className={field} value={config.login} onChange={e=>setConfig(c=>({...c,login:e.target.value}))}/></label>
 <label className="col-span-2 text-xs">Имя отправителя<input className={field} value={config.display_name??""} onChange={e=>setConfig(c=>({...c,display_name:e.target.value}))} placeholder="Имя Фамилия"/><span className="mt-1 block text-[var(--muted)]">{config.display_name?.trim()?config.display_name+" <"+config.login+">":config.login}</span></label>
 <label className="col-span-2 text-xs">Пароль<input type="password" autoComplete="new-password" className={field} value={password} onChange={e=>setPassword(e.target.value)} placeholder="Сохранённый пароль или пароль IMAP"/></label>
 <label className="col-span-2 text-xs">Сохранение отправленных<select className={field} value={config.sent_mode??"auto"} onChange={e=>setConfig(c=>({...c,sent_mode:e.target.value as "auto"|"server"|"client"}))}><option value="auto">Автоматически (рекомендуется)</option><option value="server">Почтовый сервер сохраняет сам</option><option value="client">Сохраняет Barabachka (IMAP APPEND)</option></select><span className="mt-1 block text-[var(--muted)]">{(config.sent_mode??"auto")==="auto"?"Проверяет наличие серверной копии и сохраняет её через IMAP при повторном отсутствии после паузы 15 секунд.":config.sent_mode==="server"?"Если сервер не сохраняет копии сам, выберите автоматический режим.":"Проверяет наличие копии и сохраняет её через IMAP без ожидания. SMTP повторно не используется."}</span></label>
 <label className="col-span-2 text-xs">Папка отправленных<select className={field} value={config.sent_folder??""} onChange={e=>setConfig(c=>({...c,sent_folder:e.target.value}))}><option value="">Автоматически (Sent)</option>{folders.filter(f=>!f.attributes.some(a=>/trash|junk|noselect/i.test(a))).map(f=><option key={f.name} value={f.name}>{f.name}</option>)}</select></label>
 <div className="col-span-2 flex flex-wrap gap-2"><button disabled={!valid||busy} onClick={()=>void run(false)} className="rounded border border-[var(--border)] px-3 py-2 text-xs">Проверить</button><button disabled={!valid||busy} onClick={()=>void run(true)} className="rounded bg-[var(--accent)] px-3 py-2 text-xs text-[var(--on-accent)]">Проверить и сохранить</button></div>
 </fieldset>{busy&&<p className="mt-2 text-xs">Проверка SMTP…</p>}{notice&&<p role="status" className="mt-2 text-xs">{notice}</p>}{error&&<p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}{showSignatures&&<SignatureSettings accountKey={key} login={account.login}/>}</details>;
}
