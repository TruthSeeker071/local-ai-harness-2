// Temporary probe (deleted before commit).
use harness_core::agents::plan_team;
use harness_core::catalog::Catalog;
use harness_core::hardware;
use harness_core::memory;
use harness_core::picker::{self, PickContext, UserRequest};
use std::collections::HashSet;

#[test]
fn probe() {
    let cat = Catalog::embedded();
    let installed = HashSet::new();
    for p in hardware::profile_names() {
        let hw = hardware::simulate(p).unwrap();
        let req = UserRequest { text: "Research and compare Rust, Go and Zig for a CLI tool, with sources.".into(), ..Default::default() };
        let cls = picker::classify_rules(&req);
        let ctx = PickContext { hardware: &hw, catalog: &cat, installed: &installed, feedback: None, speeds: None, allow_download: true, curated_only: true };
        let pick = picker::pick(&cls, &ctx).unwrap();
        let plan = plan_team(&cls, &pick, &hw, &cat);
        let lead = cat.get(&pick.model_id).unwrap();
        let f = lead.file(&pick.quant).unwrap();
        let shared = memory::fit_model(&hw, lead, f, false, plan.ctx_per_slot(), plan.engine_slots.max(1));
        println!("{p:13} {} {:?} par={} slots={} helper={:?} ctx={} verdict(shared slots)={:?} avail={:.1} need1={:.1}",
            pick.model_id, plan.mode, plan.helpers_parallel, plan.engine_slots, plan.helper_model_id, plan.ctx_per_slot(), shared.verdict,
            hw.available_memory_bytes as f64/1e9, pick_need(&hw, lead, f, pick.context_tokens) as f64 / 1e9);
        if let Some(hid) = &plan.helper_model_id {
            let h = cat.get(hid).unwrap();
            let need = memory::Need {
                weights_bytes: memory::weights_bytes(lead, f, false) + memory::weights_bytes(h, &h.files[0], false),
                kv_bytes: memory::kv_bytes(&lead.kv, plan.lead_ctx, 1) + memory::kv_bytes(&h.kv, plan.ctx_per_helper, plan.helpers_parallel),
                overhead_bytes: memory::overhead_bytes(1) + memory::overhead_bytes(plan.helpers_parallel),
            };
            println!("    separate helper verdict {:?}", memory::check_fit(&hw, need).verdict);
        }
    }
    for m in cat.models.iter() {
        let q: Vec<String> = m.files.iter().map(|f| format!("{}={:.2}GB", f.quant, f.size_bytes as f64 / 1e9)).collect();
        println!("{:20} {:?} kv={:?} ctxmax={} {}", m.id, m.curated, m.kv, m.context_max, q.join(" "));
    }
}

fn pick_need(hw: &harness_core::HardwareSnapshot, e: &harness_core::ModelEntry, f: &harness_core::catalog::ModelFile, ctx: u32) -> u64 {
    memory::fit_model(hw, e, f, false, ctx, 1).need.total()
}
