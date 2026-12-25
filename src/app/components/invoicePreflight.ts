import {invoke} from "@tauri-apps/api/core";
import type {DraftAttachment} from "./draftAttachments";
import type {DialogsApi} from "./Dialogs";

export async function confirmInvoiceSend(dialogs:DialogsApi,account:string,parent:string|undefined,to:string,attachments:DraftAttachment[]=[]):Promise<boolean>{
  const pdfs=attachments.filter(a=>a.name.toLowerCase().endsWith(".pdf"));
  let message="Получатель: "+to;
  let warning=false;
  if(parent&&pdfs.length){
    if(pdfs.length>3||pdfs.reduce((n,a)=>n+a.bytes.length,0)>4*1024*1024){
      message+="\n\nПредварительная проверка пропущена: превышен лимит PDF.";
    }else{
      try{
        const result=await invoke<{warnings:string[];checked:number;note:string}>("check_draft_invoice",{account,inReplyTo:parent,attachments:pdfs.map(a=>({name:a.name,bytes:a.bytes}))});
        warning=result.warnings.length>0;
        message+="\n\n"+(warning?result.warnings.join("\n\n"):result.note);
      }catch{message+="\n\nПредварительная проверка недоступна. Проверьте вложения самостоятельно.";}
    }
  }
  return dialogs.confirm({title:warning?"Проверьте расхождения перед отправкой":"Отправить письмо?",message,confirmLabel:warning?"Отправить всё равно":"Отправить",cancelLabel:warning?"Вернуться к письму":"Отмена"});
}
