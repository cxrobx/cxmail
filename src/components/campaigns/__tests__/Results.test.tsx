import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Forecast, Outcome, Results } from "../Results";
import { api } from "@/lib/tauri";
import type { CampaignDetail, CampaignRecipient } from "@/types/campaigns";

vi.mock("@/lib/tauri", () => ({api:{campaigns:{
  planFile:vi.fn(),stage:vi.fn(),outcome:vi.fn(),approve:vi.fn(),resume:vi.fn(),
}}}));
const forecast = { remaining: 240, before_expiry: 100, expiry: "2027-01-19T13:00:00Z",
  finish: "2027-02-11", sharing: 1, scheduled: 120, grouped: 120, next: null };
const detail = {
  summary:{id:"test",status:"approved",counts:{pending:2,sends_failed:0,sends_unknown:0,bounced:0}},
  steps:[{},{}],steps_sha256:"steps",list_sha256:"list",
  recipients:[{id:1,email:"one@example.org",status:"pending"},{id:2,email:"two@example.org",status:"pending"}],
  performance:{variants:{Original:{contacted:5,interested:1}},assignments:{3:"Original"},
    forecast,health:null,replies:{3:"review"},outcomes:{3:[]}},
} as unknown as CampaignDetail;
describe("campaign results",()=>{
  it("warns if approval will run out",()=>{
    render(<Forecast data={forecast}/>);
    expect(screen.getByText(/100 of 240 sends/)).toBeTruthy();
    expect(screen.getByText(/Review again/)).toBeTruthy();
  });
  it("rejects stale plans and requires an explicit action to stage",async()=>{
    const assignment={variant:"A",subject:"Local topic",opener:"Hello",followup:"See a sample",timezone:"America/New_York"};
    const plan={campaign_id:"test",sender_name:"Sam",assignments:{1:assignment,2:{...assignment,variant:"B"}}};
    vi.mocked(api.campaigns.planFile).mockResolvedValueOnce(JSON.stringify({...plan,assignments:{}})).mockResolvedValueOnce(JSON.stringify(plan));
    render(<Results detail={detail} reload={()=>{}}/>);
    expect(screen.getByText("1 (20.0%)")).toBeTruthy();
    fireEvent.click(screen.getByText("Review prepared plan"));
    await screen.findByRole("alert");
    expect(screen.queryByText("Pause and stage for approval")).toBeNull();
    fireEvent.click(screen.getByText("Review prepared plan"));
    const stage=await screen.findByText("Pause and stage for approval");
    expect(api.campaigns.stage).not.toHaveBeenCalled();
    fireEvent.click(stage);
    await waitFor(()=>expect(api.campaigns.stage).toHaveBeenCalledWith(plan,"steps","list"));
    expect(api.campaigns.approve).not.toHaveBeenCalled();
    expect(api.campaigns.resume).not.toHaveBeenCalled();
  });
  it("attributes manual results to this recipient alone",async()=>{
    render(<Outcome detail={detail} recipient={{id:3} as CampaignRecipient} reload={()=>{}}/>);
    fireEvent.change(screen.getByLabelText("Reply classification"),{target:{value:"referral"}});
    await waitFor(()=>expect(api.campaigns.outcome).toHaveBeenCalledWith("test",3,"reply","referral"));
  });
});
