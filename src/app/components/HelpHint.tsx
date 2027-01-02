"use client";
import {useId,useRef} from "react";
import {CircleHelp} from "lucide-react";

/** Native top-layer popover works inside dialogs without clipping. */
export default function HelpHint({label,children}:{label:string;children:React.ReactNode}){
  const id=useId();
  const panel=useRef<HTMLSpanElement>(null);
  return <span className="inline-flex shrink-0 align-middle">
    <button type="button" className="ui-help" aria-label={"Справка: "+label} popoverTarget={id}
      onClick={e=>{
        const el=panel.current;
        if(!el)return;
        const r=e.currentTarget.getBoundingClientRect();
        const width=Math.min(300,window.innerWidth-24);
        el.style.width=width+"px";
        el.style.left=Math.max(12,Math.min(r.left,window.innerWidth-width-12))+"px";
        const above=window.innerHeight-r.bottom<220&&r.top>220;
        el.style.top=above?"auto":Math.min(r.bottom+6,window.innerHeight-80)+"px";
        el.style.bottom=above?(window.innerHeight-r.top+6)+"px":"auto";
      }}><CircleHelp size={15}/></button>
    <span id={id} ref={panel} popover="auto" className="ui-help-popover" role="note">{children}</span>
  </span>;
}
