import { useState } from "react";
import { api } from "@/lib/tauri";
import { CampaignResponses } from "./ReplyContext";
import type { CampaignDetail, CampaignRecipient, ExperimentPlan, SendForecast } from "@/types/campaigns";

export function Forecast({ data: f }: { data?: SendForecast }) {
  if (!f?.remaining) return null;
  const short = f.remaining - f.before_expiry;
  return <div className="space-y-1 text-xs text-content-secondary">
    <div>Estimated finish <strong className="text-content">{f.finish ?? "undetermined"}</strong>
      {f.sharing > 0 && ` · Shared mailbox with ${f.sharing} other campaign(s)`}
      {f.scheduled > 0 && ` · ${f.scheduled} local windows · ${f.grouped} district limits`}
    </div>
    <div className={short ? "text-warning" : ""}>{f.before_expiry} of {f.remaining} sends estimated before {new Date(f.expiry).toLocaleDateString()}.
      {short > 0 && " Review again to finish."} Assumes no replies and timely renewals.</div>
  </div>;
}

/** `readOnly`: campaigns run on another Mac, which keeps replies, outcomes and plan files. */
type Props = { detail: CampaignDetail; reload: () => void; readOnly?: boolean };
const metrics = ["assigned","contacted","followed","interested","referral","declined","automatic","review","unsubscribed","bounced","gift","meeting","signup","activated","customer"];
export function Results({detail: d, reload, readOnly = false}: Props) {
  const [plan,setPlan]=useState<ExperimentPlan>();
  const [error,setError]=useState("");
  const [busy,setBusy]=useState(false);
  const p=d.performance;
  if (!p) return <p>Campaign data unavailable.</p>;
  const arms=Object.entries(p.variants);
  async function read(file?: File) {
    setPlan(undefined);
    setError("");
    try {
      if(file && file.size > 8000000) throw Error("File exceeds 8 MB.");
      const source=file ? await file.text() : await api.campaigns.planFile(d.summary.id);
      if (!source) throw Error("No prepared plan found. Choose a file below.");
      const candidate: ExperimentPlan=JSON.parse(source);
      const keys=Object.keys(candidate.assignments);
      const pending=d.recipients.filter(r=>r.status==="pending");
      if(candidate.campaign_id!==d.summary.id || typeof candidate.sender_name!=="string" ||
         keys.length!==pending.length || !pending.every(r=>{
           const a=candidate.assignments[r.id];
           return a && [a.variant,a.timezone,a.subject,a.opener,a.followup].every(x=>typeof x==="string" && x.trim()) && (a.district==null || typeof a.district==="string");
         })) throw Error("Choose a current plan matching this campaign and its pending recipients.");
      setPlan(candidate);
    } catch(e) {setError(String(e))}
  }
  async function stage(){
    if(!plan || busy)return;
    setBusy(true);
    try {await api.campaigns.stage(plan,d.steps_sha256,d.list_sha256);setPlan(undefined);reload()}
    catch(e){setError(String(e))}finally{setBusy(false)}
  }
  return <section className="space-y-4 text-xs text-content-secondary">
    {!readOnly && <CampaignResponses detail={d}/>}
    <h3 className="font-semibold text-content">Outcomes by recipient</h3>
    <div className="overflow-x-auto">
      <table className="w-full text-right tabular-nums">
        <thead><tr><th className="text-left">Measure</th>{arms.map(([a])=><th key={a}>{a}</th>)}</tr></thead>
        <tbody>{metrics.map(m=><tr key={m} className="border-t border-border-subtle">
          <td className="py-1 text-left capitalize">{m==="review"?"Needs review":m==="gift"?"Report engagement":m}</td>
          {arms.map(([a,v])=><td key={a}>{v[m]??0}{m==="interested" && !!v.contacted && ` (${(100*(v[m]??0)/v.contacted).toFixed(1)}%)`}</td>)}
        </tr>)}</tbody>
      </table>
    </div>
    <p>Interest uses unique contacts as the denominator. {readOnly ? "Replies are in your inbox. Record outcomes on the Mac that runs the campaigns." : "Check the suggested reply label under a person’s email. Record product matches and meetings there too."}</p>
    <h3 className="font-semibold text-content">Mailbox health</h3>
    <p>{d.summary.counts.sends_failed} failed · {d.summary.counts.sends_unknown} uncertain · {d.summary.counts.bounced} bounced</p>
    <p>{p.health ?? "No authentication check yet. Delivery to the inbox is unconfirmed."}</p>
    {!readOnly && d.steps.length===2 && d.summary.counts.pending>0 && !["stopped","completed"].includes(d.summary.status) && arms.every(([a])=>a==="Original") &&
      <div className="space-y-3 border-t border-border-subtle pt-3">
        <h3 className="font-semibold text-content">Compare new outreach</h3>
        <p>Import a campaign plan for pending recipients. Anyone already contacted stays on their existing sequence.</p>
        <button type="button" className="block rounded bg-accent px-3 py-2 text-white" disabled={busy} onClick={()=>void read()}>Review prepared plan</button>
        <input aria-label="Experiment plan" type="file" accept=".json" disabled={busy} onChange={e=>{const f=e.target.files?.[0];if(f)void read(f);e.target.value=""}}/>
        {plan && <>
          <p>From {plan.sender_name} · {Object.keys(plan.assignments).length} recipients · local and sender hours must overlap. One message per district in 24 hours where assigned.</p>
          <div className="max-h-64 space-y-1 overflow-y-auto">
            {d.recipients.filter(r=>r.status==="pending").map(r=>{
              const a=plan.assignments[r.id];
              return a && <details key={r.id}><summary className="cursor-pointer">{a.variant} · {r.email} · {a.timezone} · {a.district}</summary>
              <div className="whitespace-pre-wrap p-2">{[a.subject,a.opener,a.followup].join("\n\n")}</div></details>;
            })}
          </div>
          <button type="button" className="rounded bg-accent px-3 py-2 text-white" disabled={busy} onClick={()=>void stage()}>Pause and stage for approval</button>
        </>}
        {error && <p role="alert" className="text-error">{error}</p>}
      </div>}
  </section>
}
export function Outcome({detail:d, recipient:r, reload, readOnly = false}: Props & {recipient:CampaignRecipient}) {
  const [error,setError]=useState("");
  const [busy,setBusy]=useState(false);
  const p=d.performance;
  if(!p)return null;
  const flags=p.outcomes[r.id];
  if(readOnly)return <div>{[p.assignments[r.id],p.replies[r.id],...(flags??[])].filter(Boolean).join(" · ")}</div>;
  async function save(kind:string,value:string){
    setBusy(true);
    try{await api.campaigns.outcome(d.summary.id,r.id,kind,value);reload()}
    catch(e){setError(String(e))}finally{setBusy(false)}
  }
  return <div>{p.assignments[r.id]}{flags && <details>
    <summary className="cursor-pointer text-accent">{[p.replies[r.id],...flags].filter(Boolean).join(" · ") || "Record outcome"}</summary>
    {p.replies[r.id] && <select aria-label="Reply classification" disabled={busy} value={p.replies[r.id]} onChange={e=>void save("reply",e.target.value)}>
      {["interested","referral","declined","automatic","review"].map(k=><option key={k}>{k}</option>)}
      <option value="">Reset suggestion</option>
    </select>}
    {["gift","meeting","signup","activated","customer"].map(k=><label key={k} className="block"><input type="checkbox" checked={flags.includes(k)} disabled={busy} onChange={e=>void save(k,e.target.checked?"yes":"")}/> {k}</label>)}
    {error && <p role="alert">{error}</p>}
  </details>}</div>
}
