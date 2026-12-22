//! The shared piece budget (spec §6): at most `MAX_PIECES` pieces of all kinds at once: snow, fragments, bits in the air
//! (lying pieces in flight among them), sparks and bodies.

use super::field::MAX_PIECES;

/// How many more pieces fit, `used` being each kind's count.
pub fn room(used: &[usize]) -> usize {
    MAX_PIECES.saturating_sub(used.iter().sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::effects::sim::bodies::Bodies;
    use crate::screens::effects::sim::field::Field;
    use crate::screens::effects::sim::fx::{Fx, Spark};
    use crate::screens::effects::sim::rng::EffectsRng;

    #[test]
    fn every_kind_counts_against_900() {
        let mut rng = EffectsRng::new(1);
        let mut field = Field::new(800, 400.0, 300.0, &mut rng);
        assert_eq!(field.pieces().len(), 800);
        let mut fx = Fx::new();
        fx.set_room(room(&[field.pieces().len() + field.frags().len()]));
        let spark = Spark {
            life: 500.0,
            max: 500.0,
            r: 1.0,
            ..Spark::default()
        };
        let taken = (0..200).filter(|_| fx.push(spark)).count();
        assert_eq!(taken, 100);
        // The field sees the others: no room is left for snow either.
        field.set_others(fx.len());
        assert_eq!(field.room(), 0);
        let mut bodies = Bodies::new();
        bodies.set_room(room(&[field.pieces().len(), fx.len()]));
        assert!(
            !bodies.throw(10.0, 10.0, 0.0, 1.0, 0, &mut rng),
            "a body at 900"
        );
        // A spark less frees one.
        bodies.set_room(room(&[field.pieces().len(), fx.len() - 1]));
        assert!(bodies.throw(10.0, 10.0, 0.0, 1.0, 0, &mut rng));
    }
}
