mod engine_draw;
mod mismatch;

pub use engine_draw::EngineDraw;
pub use mismatch::Mismatch;

use super::DrawResources;
use hashbrown::{HashMap, HashSet};
use p101_mirror::plan::FramePlan;
use p101_scene::{stream::NodeId, world_split::DrawId};

#[derive(Default)]
pub struct Verifier {
    units: HashMap<NodeId, Result<HashMap<u32, ExpectedDraw>, Mismatch>>,
    pub compared_units: HashSet<NodeId>,
}

#[derive(Default)]
pub struct Outcome {
    pub verified_units: Vec<NodeId>,
    /// The meshes of these units that are no units themselves.
    pub verified_meshes: HashSet<NodeId>,
    pub mismatches: Vec<Mismatch>,
}

struct ExpectedDraw {
    index: usize,
    engine_call_count: usize,
}

impl Verifier {
    const MAX_UNITS_PER_FRAME: usize = 256;

    pub fn add(&mut self, id: DrawId, index: usize) {
        let DrawId { unit, member } = id;
        let has_room =
            self.units.len() < Self::MAX_UNITS_PER_FRAME || self.units.contains_key(&unit);
        if self.compared_units.contains(&unit) || !has_room {
            return;
        }
        let expected = ExpectedDraw {
            index,
            engine_call_count: 0,
        };
        let unit = self.units.entry(unit);
        if let Ok(draws) = unit.or_insert_with(|| Ok(HashMap::new())) {
            draws.insert(member, expected);
        }
    }

    pub fn compare(
        &mut self,
        plan: &FramePlan,
        resources: &DrawResources,
        engine: &EngineDraw<'_>,
    ) {
        let DrawId { unit, member } = engine.id;
        let Some(Ok(draws)) = self.units.get_mut(&unit) else {
            return;
        };
        let result = match draws.get_mut(&member) {
            Some(expected) => expected.compare_next_call(plan, resources, engine),
            None => Err(Mismatch::Unplanned),
        };
        if let Err(mismatch) = result {
            self.units.insert(unit, Err(mismatch));
        }
    }

    pub fn take_outcome(&mut self, plan: &FramePlan) -> Outcome {
        let mut outcome = Outcome::default();
        for (unit, draws) in self.units.drain() {
            self.compared_units.insert(unit);
            if let Ok(draws) = &draws
                && draws.values().all(|draw| draw.engine_call_count == 0)
            {
                continue;
            }
            let meshes = draws.and_then(|draws| {
                let meshes = draws.values().map(|draw| draw.check_call_count(plan));
                meshes.collect::<Result<Vec<_>, _>>()
            });
            match meshes {
                Ok(meshes) => {
                    outcome.verified_units.push(unit);
                    let members = meshes.into_iter().filter(|mesh| *mesh != unit);
                    outcome.verified_meshes.extend(members);
                }
                Err(mismatch) => outcome.mismatches.push(mismatch),
            }
        }
        outcome
    }
}

impl ExpectedDraw {
    fn compare_next_call(
        &mut self,
        plan: &FramePlan,
        resources: &DrawResources,
        engine: &EngineDraw<'_>,
    ) -> Result<(), Mismatch> {
        let draw = plan.draw(self.index).ok_or(Mismatch::Unplanned)?;
        debug_assert_eq!(draw.id, engine.id);
        let (state, _) = resources.find(&draw).map_err(|_| Mismatch::Unplanned)?;
        engine.compare(&draw, state, self.engine_call_count)?;
        self.engine_call_count += 1;
        Ok(())
    }

    fn check_call_count(&self, plan: &FramePlan) -> Result<NodeId, Mismatch> {
        let draw = plan.draw(self.index).ok_or(Mismatch::Unplanned)?;
        let ours = EngineDraw::expected_calls(&draw).count();
        let engine = self.engine_call_count;
        if engine != ours {
            return Err(Mismatch::CallCount { engine, ours });
        }
        Ok(draw.mesh)
    }
}
