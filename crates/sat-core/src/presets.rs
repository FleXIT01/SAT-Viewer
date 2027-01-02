use crate::model::{DeliverySystem, Fec, Modulation, Polarization, Satellite, Transponder};

pub fn astra_19_2_e() -> Satellite {
    Satellite::new("Astra 19.2E", 192)
}

pub fn eutelsat_9_e() -> Satellite {
    Satellite::new("Eutelsat 9E", 90)
}

pub fn satellites() -> Vec<Satellite> {
    vec![astra_19_2_e(), eutelsat_9_e()]
}

pub fn startup_transponders() -> Vec<Transponder> {
    let position = 192;
    let entries: [(u64, Polarization, u32, Fec, DeliverySystem); 6] = [
        // ORF 1 HD, ServusTV HD. Nominally 11302.75 MHz, see Transponder::shifted.
        (
            11_304_000_000,
            Polarization::Horizontal,
            22_000_000,
            Fec::F2_3,
            DeliverySystem::DvbS2,
        ),
        (
            11_494_000_000,
            Polarization::Horizontal,
            22_000_000,
            Fec::F2_3,
            DeliverySystem::DvbS2,
        ),
        (
            11_836_000_000,
            Polarization::Horizontal,
            27_500_000,
            Fec::F3_4,
            DeliverySystem::DvbS,
        ),
        (
            12_266_000_000,
            Polarization::Horizontal,
            27_500_000,
            Fec::F3_4,
            DeliverySystem::DvbS,
        ),
        (
            12_692_000_000,
            Polarization::Horizontal,
            22_000_000,
            Fec::F5_6,
            DeliverySystem::DvbS,
        ),
        (
            12_460_000_000,
            Polarization::Vertical,
            27_500_000,
            Fec::F3_4,
            DeliverySystem::DvbS2,
        ),
    ];
    entries
        .iter()
        .map(|(frequency, polarization, symbol_rate, fec, system)| {
            let mut transponder = Transponder::new(*frequency, *polarization, *symbol_rate);
            transponder.fec = *fec;
            transponder.system = *system;
            transponder.modulation = if *system == DeliverySystem::DvbS2 {
                Modulation::Auto
            } else {
                Modulation::Qpsk
            };
            transponder.with_orbital_position(position)
        })
        .collect()
}

pub fn serialise_transponders(transponders: &[Transponder]) -> String {
    transponders
        .iter()
        .map(|transponder| {
            format!(
                "{} {} {} {}/{} {}",
                transponder.frequency_hz / 1_000_000,
                transponder.polarization.name(),
                transponder.symbol_rate / 1000,
                transponder.fec.name(),
                transponder.modulation.name(),
                transponder.system.name()
            )
        })
        .collect::<Vec<String>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_list_is_well_formed() {
        let transponders = startup_transponders();
        assert_eq!(transponders.len(), 6);
        for transponder in &transponders {
            assert!(transponder.symbol_rate >= 2_000_000);
            assert_eq!(transponder.orbital_position_tenths, Some(192));
        }
        let unique: std::collections::HashSet<String> =
            transponders.iter().map(|t| t.key()).collect();
        assert_eq!(unique.len(), transponders.len());
    }

    #[test]
    fn serialised_list_is_human_readable() {
        let text = serialise_transponders(&startup_transponders());
        assert!(text.contains("12692 H 22000 5/6"));
        assert!(text.lines().count() == 6);
    }
}
