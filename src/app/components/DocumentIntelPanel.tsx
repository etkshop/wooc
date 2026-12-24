"use client";

import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import RequestPriceHistory from "./RequestPriceHistory";

export type DocumentIntelField = { field: string; value: string; excerpt?: string; manual?: boolean; originalValue?: string };
export type DocumentIntelItem = {
  id: number;
  rawDescription: string;
  name: string | null;
  article: string | null;
  manufacturer: string | null;
  quantity: string | null;
  unit: string | null;
  attributes?: Record<string, unknown>;
  confidence: number;
  evidence?: { field: string; excerpt: string }[];
};
export type DocumentIntelRevision = { id: number; createdAt: number; kind: string; status: string; customerName: string; externalNumber: string; itemsCount: number };
export type DocumentIntelData = {
  documentId: number | null;
  classification: {
    kind: string; confidence: number; status: string; reasons: string[];
    fields: DocumentIntelField[];
  } | null;
  items: DocumentIntelItem[];
  revisions?: DocumentIntelRevision[];
};

const KIND_LABELS: Record<string, string> = {
  request: "Заявка", invoice: "Счёт", commercial_offer: "Коммерческое предложение",
  contract: "Договор", specification: "Спецификация", unknown: "Не определено",
};
const FIELD_LABELS: Record<string, string> = {
  customer_name: "Заказчик", external_number: "Номер", requested_delivery_date: "Срок поставки",
  inn: "ИНН", kpp: "КПП", ogrn: "ОГРН", address: "Адрес", payment_terms: "Условия оплаты",
  delivery_terms: "Условия поставки", offer_validity: "Действительно до",
  contract_subject: "Предмет", currency: "Валюта",
};

type FieldDraft = { field: string; value: string };
type ItemDraft = { id: number; name: string; article: string; manufacturer: string; quantity: string; unit: string; price: string; unitPrice: string; currency: string; vatRate: string; vatBasis: string; priceConfirmed: boolean };

export default function DocumentIntelPanel({
  attachmentId, filename, loading, error, data, onData, onClose, onError, onOpenMail,
}: {
  attachmentId: number;
  filename: string;
  loading: boolean;
  error: string;
  data: DocumentIntelData | null;
  onData: (data: DocumentIntelData) => void;
  onClose: () => void;
  onError: (message: string) => void;
  onOpenMail?: (login: string, header: unknown) => void;
}) {
  const [editing, setEditing] = useState<{ fields: FieldDraft[]; items: ItemDraft[]; addField: string; addValue: string } | null>(null);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState("");

  useEffect(() => { setEditing(null); setNotice(""); }, [attachmentId]);
  useEffect(() => { if (!data) setEditing(null); }, [data]);

  const availableFields = useMemo(() => {
    if (!editing) return [];
    const used = new Set(editing.fields.map(f => f.field));
    return Object.keys(FIELD_LABELS).filter(field => !used.has(field));
  }, [editing]);

  const beginEdit = () => {
    if (!data?.classification) return;
    setNotice("");
    setEditing({
      fields: data.classification.fields.map(f => ({ field: f.field, value: f.value })),
      items: data.items.map(item => ({
        id: item.id, name: item.name ?? "", article: item.article ?? "", manufacturer: item.manufacturer ?? "",
        quantity: item.quantity ?? "", unit: item.unit ?? "",
        price: item.attributes?.price != null ? String(item.attributes.price) : "",
        unitPrice: String(item.attributes?.unitPrice ?? ""),
        currency: String(item.attributes?.currency ?? ""),
        vatRate: String(item.attributes?.vatRate ?? ""),
        vatBasis: String(item.attributes?.vatBasis ?? ""),
        priceConfirmed: false,
      })),
      addField: "", addValue: "",
    });
  };

  const review = async (payload: Record<string, unknown>, done: string) => {
    setSaving(true); setNotice("");
    try {
      const updated = await invoke<DocumentIntelData>("document_intel_review", { attachmentId, edit: payload });
      onData(updated); setEditing(null); setNotice(done);
    } catch (cause) { onError(String(cause)); }
    finally { setSaving(false); }
  };

  const saveEdit = async () => {
    if (!editing || !data?.classification) return;
    const originalFields = new Map(data.classification.fields.map(f => [f.field, f.value]));
    const fields = editing.fields
      .filter(f => f.value !== (originalFields.get(f.field) ?? ""))
      .map(f => ({ field: f.field, value: f.value.trim() }));
    if (editing.addField && editing.addValue.trim()) fields.push({ field: editing.addField, value: editing.addValue.trim() });
    const originalItems = new Map(data.items.map(item => [item.id, item]));
    const items: Record<string, unknown>[] = [];
    for (const draft of editing.items) {
      const original = originalItems.get(draft.id);
      if (!original) continue;
      const origPrice = original.attributes?.price != null ? String(original.attributes.price) : "";
      const offer = data.classification.kind==="commercial_offer";
      const priceChanged = offer && (draft.unitPrice!==String(original.attributes?.unitPrice??"") || draft.currency!==String(original.attributes?.currency??"") || draft.vatRate!==String(original.attributes?.vatRate??"") || draft.vatBasis!==String(original.attributes?.vatBasis??"") || draft.priceConfirmed);
      const identityChanged = draft.name !== (original.name??"") || draft.article !== (original.article??"") || draft.manufacturer !== (original.manufacturer??"") || draft.unit !== (original.unit??"");
      if (offer && draft.priceConfirmed && (!/^\d+(?:[.,]\d{1,2})?$/.test(draft.unitPrice.trim()) || !draft.unit.trim() || !["RUB","USD","EUR","CNY","KZT"].includes(draft.currency) || !["included","excluded","exempt"].includes(draft.vatBasis) || (draft.vatBasis==="exempt" ? draft.vatRate!=="без НДС" : !/^\d{1,2}%$|^100%$/.test(draft.vatRate)))) {
        onError("Укажите подтверждённую цену за единицу, единицу измерения, валюту и корректный НДС."); return;
      }
      const changed = draft.name !== (original.name ?? "") || draft.article !== (original.article ?? "")
        || draft.manufacturer !== (original.manufacturer ?? "") || draft.quantity !== (original.quantity ?? "")
        || draft.unit !== (original.unit ?? "") || draft.price !== origPrice || priceChanged;
      if (!changed) continue;
      const attrs = { ...(original.attributes ?? {}) };
      if (draft.price.trim()) attrs.price = draft.price.trim(); else delete attrs.price;
      if (offer && (priceChanged || identityChanged)) {
        for (const k of ["unitPrice","currency","vatRate","vatBasis","priceConfirmed"]) delete attrs[k];
        if (draft.priceConfirmed) {
          attrs.unitPrice=draft.unitPrice.trim();
          attrs.currency=draft.currency;
          attrs.vatRate=draft.vatRate;
          attrs.vatBasis=draft.vatBasis;
          attrs.priceConfirmed=true;
        }
      }
      items.push({
        id: draft.id, name: draft.name, article: draft.article, manufacturer: draft.manufacturer,
        quantity: draft.quantity, unit: draft.unit, attributes: attrs,
      });
    }
    if (!fields.length && !items.length) { setEditing(null); return; }
    await review({ fields, items }, "Изменения сохранены, исходные значения и ревизия зафиксированы");
  };

  const reanalyze = async () => {
    setSaving(true); setNotice("");
    try {
      const updated = await invoke<DocumentIntelData>("document_intel_reanalyze", { attachmentId });
      onData(updated); setEditing(null); setNotice("Анализ повторён; подтверждённые вручную значения сохранены");
    } catch (cause) { onError(String(cause)); }
    finally { setSaving(false); }
  };

  const revisionLabel = (revision: DocumentIntelRevision) => {
    const date = new Date(revision.createdAt * 1000).toLocaleString("ru-RU");
    const kind = KIND_LABELS[revision.kind] ?? revision.kind;
    const status = revision.status === "verified" ? "подтверждено" : revision.status === "rejected" ? "отклонено" : "авто";
    return `${date} · ${kind} · ${status}${revision.customerName ? " · " + revision.customerName : ""}${revision.externalNumber ? " №" + revision.externalNumber : ""} · позиций: ${revision.itemsCount}`;
  };

  return <section className="mt-4 rounded-md border border-[var(--border)] bg-[var(--surface)] p-3 text-xs" aria-label="Анализ документа">
    <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
      <h3 className="min-w-0 truncate text-sm font-medium">Документ · {filename}</h3>
      <span className="flex items-center gap-1">
        {data?.classification && !editing && <>
          <button type="button" disabled={saving} onClick={() => void review({ status: "verified", fields: [], items: [] }, "Документ подтверждён")} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Подтвердить</button>
          <button type="button" disabled={saving} onClick={() => void review({ status: "rejected", fields: [], items: [] }, "Документ отклонён")} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Отклонить</button>
          <button type="button" disabled={saving} onClick={() => void reanalyze()} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Повторить анализ</button>
          <button type="button" disabled={saving} onClick={beginEdit} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Редактировать</button>
        </>}
        <button type="button" onClick={onClose} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" aria-label="Закрыть анализ документа">Закрыть</button>
      </span>
    </div>
    {loading && <p role="status" className="text-[var(--muted)]">Загрузка анализа…</p>}
    {error && <p role="alert" className="text-[var(--error)]">{error}</p>}
    {notice && <p role="status" className="mb-2 text-[var(--muted)]">{notice}</p>}
    {data && (!data.classification ? <p className="text-[var(--muted)]">Документ ещё не классифицирован (нужна папка с режимом обработки и завершённое извлечение).</p> : <>
      <p className="mb-2">
        <span className="font-medium">{KIND_LABELS[data.classification.kind] ?? data.classification.kind}</span>
        <span className="text-[var(--muted)]"> · уверенность {Math.round(data.classification.confidence * 100)}%{data.classification.reasons.length ? " · " + data.classification.reasons.join("; ") : ""}</span>
        <span className={data.classification.status === "verified" ? "ml-2 text-[var(--success)]" : data.classification.status === "rejected" ? "ml-2 text-[var(--error)]" : "ml-2 text-[var(--muted)]"}>
          {data.classification.status === "verified" ? "подтверждено" : data.classification.status === "rejected" ? "отклонено" : "авто"}
        </span>
      </p>
      {!editing && <>
        {data.classification.fields.length > 0 && <dl className="mb-3 grid grid-cols-[minmax(0,10rem)_minmax(0,1fr)] gap-x-2 gap-y-1">
          {data.classification.fields.map((field, index) => <div key={field.field + index} className="contents">
            <dt className="text-[var(--muted)]">{FIELD_LABELS[field.field] ?? field.field}</dt>
            <dd className="break-words text-[var(--text)]">
              {field.value || "—"}
              {field.manual && <span className="ml-1 rounded bg-[var(--selected)] px-1 text-[10px] text-[var(--muted)]" title={field.originalValue !== undefined ? "Исходное значение: " + field.originalValue : "Изменено вручную"}>вручную</span>}
            </dd>
          </div>)}
        </dl>}
        {data.items.length > 0 && <div className="space-y-1">
          <div className="font-medium">Позиции ({data.items.length})</div>
          {data.items.map(item => <div key={item.id} className="rounded border border-[var(--border)] p-2">
            <div className="flex flex-wrap gap-x-2">
              <span className="font-medium">{item.name ?? item.rawDescription}</span>
              {item.quantity && <span>{item.quantity}{item.unit ? " " + item.unit : ""}</span>}
              {item.article && <span className="text-[var(--muted)]">арт. {item.article}</span>}
              {item.manufacturer && <span className="text-[var(--muted)]">{item.manufacturer}</span>}
              {item.attributes?.price != null && <span className="text-[var(--muted)]">исходная сумма/цена {String(item.attributes.price)}</span>}
              {data.classification?.kind==="commercial_offer" && item.attributes?.priceConfirmed===true && <span className="text-[var(--success)]">Подтверждена цена за единицу: {String(item.attributes.unitPrice)} {String(item.attributes.currency)} · {String(item.attributes.vatRate)}</span>}
            </div>
            {item.evidence?.filter(evidence => evidence.excerpt).slice(0, 3).map((evidence, index) => <p key={index} className="mt-1 truncate text-[11px] text-[var(--muted)]">{evidence.excerpt}</p>)}
          </div>)}
        </div>}
        {data.classification.kind==="request" && data.classification.status!=="rejected" && data.items.length>0 && <RequestPriceHistory key={attachmentId+":"+JSON.stringify(data.items)} attachmentId={attachmentId} onOpenMail={onOpenMail}/>}
        {(data.revisions?.length ?? 0) > 0 && <details className="mt-3">
          <summary className="cursor-pointer text-[var(--muted)]">История изменений ({data.revisions!.length})</summary>
          <ul className="mt-1 space-y-1 text-[11px] text-[var(--muted)]">
            {data.revisions!.map(revision => <li key={revision.id}>{revisionLabel(revision)}</li>)}
          </ul>
        </details>}
      </>}
      {editing && <div className="space-y-3">
        <div>
          <div className="mb-1 font-medium">Реквизиты и условия</div>
          <div className="space-y-1">
            {editing.fields.map((field, index) => <label key={field.field} className="grid grid-cols-[minmax(0,10rem)_minmax(0,1fr)] items-center gap-2">
              <span className="text-[var(--muted)]">{FIELD_LABELS[field.field] ?? field.field}</span>
              <input aria-label={FIELD_LABELS[field.field] ?? field.field} className="min-w-0 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={field.value} onChange={event => setEditing(old => old ? { ...old, fields: old.fields.map((f, i) => i === index ? { ...f, value: event.target.value } : f) } : old)} />
            </label>)}
            {availableFields.length > 0 && <div className="grid grid-cols-[minmax(0,10rem)_minmax(0,1fr)] items-center gap-2">
              <select aria-label="Новое поле" className="min-w-0 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={editing.addField} onChange={event => setEditing(old => old ? { ...old, addField: event.target.value } : old)}>
                <option value="">Добавить поле…</option>
                {availableFields.map(field => <option key={field} value={field}>{FIELD_LABELS[field]}</option>)}
              </select>
              <input aria-label="Значение поля" className="min-w-0 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={editing.addValue} onChange={event => setEditing(old => old ? { ...old, addValue: event.target.value } : old)} />
            </div>}
          </div>
        </div>
        {editing.items.length > 0 && <div>
          <div className="mb-1 font-medium">Товарные позиции</div>
          <div className="space-y-2">
            {editing.items.map((item, index) => <div key={item.id} className="rounded border border-[var(--border)] p-2">
              <div className="grid grid-cols-2 gap-1.5">
                <label className="col-span-2">Наименование<input aria-label={`Наименование позиции ${index + 1}`} className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={item.name} onChange={event => setEditing(old => old ? { ...old, items: old.items.map((it, i) => i === index ? { ...it, name: event.target.value } : it) } : old)} /></label>
                <label>Артикул<input className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={item.article} onChange={event => setEditing(old => old ? { ...old, items: old.items.map((it, i) => i === index ? { ...it, article: event.target.value } : it) } : old)} /></label>
                <label>Производитель<input className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={item.manufacturer} onChange={event => setEditing(old => old ? { ...old, items: old.items.map((it, i) => i === index ? { ...it, manufacturer: event.target.value } : it) } : old)} /></label>
                <label>Количество<input className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={item.quantity} onChange={event => setEditing(old => old ? { ...old, items: old.items.map((it, i) => i === index ? { ...it, quantity: event.target.value } : it) } : old)} /></label>
                <label>Единица<input className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={item.unit} onChange={event => setEditing(old => old ? { ...old, items: old.items.map((it, i) => i === index ? { ...it, unit: event.target.value } : it) } : old)} /></label>
                <label className="col-span-2">Цена / условие<input className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs text-[var(--text)]" value={item.price} onChange={event => setEditing(old => old ? { ...old, items: old.items.map((it, i) => i === index ? { ...it, price: event.target.value } : it) } : old)} /></label>
              </div>
              {data.classification?.kind==="commercial_offer" && <div className="mt-2 space-y-2 border-t border-[var(--border)] pt-2">
                <p className="font-medium">Цена КП для исторической аналитики</p>
                <div className="grid grid-cols-2 gap-2">
                  <label>Цена за единицу<input inputMode="decimal" className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={item.unitPrice} onChange={e=>setEditing(old=>old?{...old,items:old.items.map((it,i)=>i===index?{...it,unitPrice:e.target.value,priceConfirmed:false}:it)}:old)}/></label>
                  <label>Валюта<select className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={item.currency} onChange={e=>setEditing(old=>old?{...old,items:old.items.map((it,i)=>i===index?{...it,currency:e.target.value,priceConfirmed:false}:it)}:old)}><option value="">Не выбрана</option>{["RUB","USD","EUR","CNY","KZT"].map(v=><option key={v}>{v}</option>)}</select></label>
                  <label>НДС<input placeholder="20% или без НДС" className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={item.vatRate} onChange={e=>setEditing(old=>old?{...old,items:old.items.map((it,i)=>i===index?{...it,vatRate:e.target.value,priceConfirmed:false}:it)}:old)}/></label>
                  <label>Учёт НДС<select className="mt-0.5 w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={item.vatBasis} onChange={e=>setEditing(old=>old?{...old,items:old.items.map((it,i)=>i===index?{...it,vatBasis:e.target.value,priceConfirmed:false}:it)}:old)}><option value="">Не определён</option><option value="included">Включён</option><option value="excluded">Сверх цены</option><option value="exempt">Без НДС</option></select></label>
                </div>
                <label className="flex items-start gap-2"><input type="checkbox" checked={item.priceConfirmed} onChange={e=>setEditing(old=>old?{...old,items:old.items.map((it,i)=>i===index?{...it,priceConfirmed:e.target.checked}:it)}:old)}/>Сверил цену за единицу, валюту, НДС и исполнение с оригиналом КП.</label>
                <p className="text-[var(--muted)]">Неподтверждённая сумма не попадёт в историю цен. При изменении цены или исполнения подтвердите её заново.</p>
              </div>}
            </div>)}
          </div>
        </div>}
        <div className="flex flex-wrap items-center gap-2">
          <button type="button" disabled={saving} onClick={() => void saveEdit()} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-50">{saving ? "Сохранение…" : "Сохранить изменения"}</button>
          <button type="button" disabled={saving} onClick={() => { setEditing(null); setNotice(""); }} className="rounded border border-[var(--border)] px-3 py-1.5 hover:bg-[var(--hover)] disabled:opacity-50">Отмена</button>
          <span className="text-[11px] text-[var(--muted)]">Исходный анализ и ревизии сохраняются; ручные значения защищены от повторного анализа.</span>
        </div>
      </div>}
    </>)}
  </section>;
}
