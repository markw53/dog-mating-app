//! Breeding-match scoring, ported from `backend/src/services/matchingService.ts`.

use crate::js::js_round;

pub struct MatchCriteria<'a> {
    pub breed: &'a str,
    pub gender: &'a str,
    pub age: i32,
    pub location: Option<(f64, f64)>,
    pub temperament: &'a [String],
    pub vaccinated: bool,
    pub neutered: bool,
}

pub struct MatchScore {
    pub score: i64,
    pub reasons: Vec<String>,
    pub distance: Option<f64>,
}

/// Great-circle distance in km (haversine)
pub fn distance_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    const R: f64 = 6371.0;
    let d_lat = (lat2 - lat1).to_radians();
    let d_lon = (lon2 - lon1).to_radians();
    let a = (d_lat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (d_lon / 2.0).sin().powi(2);
    R * 2.0 * a.sqrt().atan2((1.0 - a).sqrt())
}

pub fn score(source: &MatchCriteria, target: &MatchCriteria) -> MatchScore {
    const MAX_SCORE: f64 = 130.0;
    let mut score = 0i64;
    let mut reasons = Vec::new();
    let mut distance = None;

    if source.gender == target.gender {
        return MatchScore {
            score: 0,
            reasons: vec!["Same gender - not compatible".into()],
            distance,
        };
    }

    if source.breed.to_lowercase() == target.breed.to_lowercase() {
        score += 50;
        reasons.push("Same breed".into());
    } else {
        score += 10;
        reasons.push("Different breed (mixed breeding)".into());
    }

    let age_gap = (source.age - target.age).abs();
    if age_gap <= 2 {
        score += 20;
        reasons.push("Similar age".into());
    } else if age_gap <= 4 {
        score += 10;
        reasons.push("Close in age".into());
    }

    if source.vaccinated && target.vaccinated {
        score += 10;
        reasons.push("Both vaccinated".into());
    }

    if !source.neutered && !target.neutered {
        score += 10;
        reasons.push("Both not neutered".into());
    } else {
        score -= 50;
        reasons.push("One or both neutered - not suitable for breeding".into());
    }

    if let (Some((lat1, lon1)), Some((lat2, lon2))) = (source.location, target.location) {
        let d = distance_km(lat1, lon1, lat2, lon2);
        distance = Some(d);
        let km = js_round(d);
        let (points, label) = if d <= 25.0 {
            (30, "Very close")
        } else if d <= 50.0 {
            (20, "Close by")
        } else if d <= 100.0 {
            (10, "Within reach")
        } else {
            (0, "Far away")
        };
        score += points;
        reasons.push(format!("{label} ({km}km away)"));
    }

    let common = source
        .temperament
        .iter()
        .filter(|t| target.temperament.contains(t))
        .count();
    if common > 0 {
        score += 10;
        reasons.push(format!("Compatible temperament ({common} common traits)"));
    }

    let normalised = js_round(score as f64 / MAX_SCORE * 100.0).clamp(0.0, 100.0) as i64;
    MatchScore {
        score: normalised,
        reasons,
        distance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dog<'a>(gender: &'a str, breed: &'a str, temperament: &'a [String]) -> MatchCriteria<'a> {
        MatchCriteria {
            breed,
            gender,
            age: 3,
            location: None,
            temperament,
            vaccinated: true,
            neutered: false,
        }
    }

    #[test]
    fn ideal_match_scores_100() {
        let t = vec!["Friendly".to_string()];
        let mut a = dog("MALE", "Lab", &t);
        let mut b = dog("FEMALE", "lab", &t);
        a.location = Some((60.15, -1.15));
        b.location = Some((60.24, -1.15));
        let m = score(&a, &b);
        assert_eq!(m.score, 100);
        assert_eq!(m.reasons[4], "Very close (10km away)");
    }

    #[test]
    fn same_gender_is_zero() {
        let t = vec![];
        assert_eq!(score(&dog("MALE", "x", &t), &dog("MALE", "x", &t)).score, 0);
    }

    #[test]
    fn neutered_penalty_clamps_at_zero() {
        let t = vec![];
        let mut b = dog("FEMALE", "y", &t);
        b.neutered = true;
        b.vaccinated = false;
        b.age = 9;
        assert_eq!(score(&dog("MALE", "x", &t), &b).score, 0);
    }
}
