//! Everything the widget says, in French and in English.
use crate::engine::{Advice, Form, Kind, Spell, State, Votes};
use crate::net::{Hour, Sky, Weather};
use crate::radar::{Front, Nearest};
use crate::sys::{clock, local};
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);
pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}
/// Pick between the French and the English wording.
fn t(fr: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { fr }
}

macro_rules! texts {
    ($($name:ident: $fr:literal, $en:literal;)*) => { $(pub fn $name() -> &'static str { t($fr, $en) })* };
}
texts! {
    app: "Alerte pluie", "Rain alert";
    now: "maintenant", "now";
    hour_ago: "−1 h", "−1 h";
    hour_ahead: "+1 h", "+1 h";
    light: "faible", "light";
    heavy: "forte", "heavy";
    loading_radar: "Chargement du radar…", "Loading radar…";
    no_radar: "Radar indisponible", "Radar unavailable";
    loading_forecast: "Prévisions en cours de lecture…", "Loading forecast…";
    next_hours: "Prochaines heures", "Next hours";
    next_days: "Prochains jours", "Next days";
    today: "auj.", "today";
    search_hint: "Ville, adresse ou lieu", "Town, address or place";
    saved: "Mes lieux · le lieu choisi déclenche les alertes", "My places · the selected one sends alerts";
    results: "Résultats", "Results";
    nothing_found: "Aucun lieu trouvé en Europe", "Nothing found in Europe";
    licences: "Licences", "Licences";
    places_full: "8 lieux au plus : retires-en un d'abord", "8 places at most: remove one first";
    search_failed: "Recherche impossible, connexion ?", "Search failed, connection?";
    my_position: "Ma position", "My position";
    locating: "Recherche de ta position…", "Finding your position…";
    location_off: "Localisation désactivée dans Windows", "Location is turned off in Windows";
    location_failed: "Position introuvable", "Position not found";
    settings: "Réglages", "Settings";
    alerts: "Alertes pluie", "Rain alerts";
    approach: "Nuages en approche", "Clouds on their way";
    from_level: "À partir de", "Starting at";
    reminder: "Rappel (minutes avant)", "Reminder (minutes before)";
    night: "Silence de 22 h à 7 h", "Quiet from 10 pm to 7 am";
    warnings: "Vigilance orange et rouge (France)", "Orange and red warnings (France)";
    sound: "Son des notifications", "Notification sound";
    snow_hail: "Neige et grêle", "Snow and hail";
    ending: "Fin de la pluie", "End of the rain";
    desktop: "Affiché sur le bureau", "Shown on the desktop";
    desktop_tip: "Sinon, il ne sort qu'en cliquant sur la goutte, près de l'horloge. Les alertes continuent.", "If off, it only comes out when you click the drop by the clock. Alerts go on.";
    rainy: "Jours de pluie : moins d'alertes", "Rainy days: fewer alerts";
    rainy_tip: "Quand il pleut sans arrêt ou par averses à répétition, ne dit plus que si ça se renforce, faiblit ou s'arrête.", "When it rains all day or shower after shower, only tells you if it gets heavier, eases off or stops.";
    theme: "Thème", "Theme";
    theme_tip: "Auto suit le thème choisi dans Windows.", "Auto follows the theme set in Windows.";
    on_map: "Choisir sur la carte", "Choose on the map";
    map_help: "Fais glisser la carte ou clique sur l'endroit", "Drag the map, or click the spot";
    choose_here: "Choisir ce lieu", "Choose this place";
    naming: "Un instant…", "One moment…";
    no_map: "Carte indisponible, connexion ?", "No map, connection?";
    simulation: "Simulation", "Simulation";
    simulate: "Simuler une averse", "Simulate a shower";
    simulated: "Averse simulée, en accéléré", "Simulated shower, sped up";
    see_radar: "Voir le radar", "See the radar";
    mute: "Silence 1 h", "Mute for 1 h";
    muted: "Notifications coupées pendant 1 h", "Notifications muted for 1 h";
    unmuted: "Notifications rétablies", "Notifications are back";
    trips: "Mes trajets", "My trips";
    home: "Maison", "Home";
    work: "Travail", "Work";
    go: "Départ au travail", "Leave for work";
    back: "Sortie du travail", "Leave work";
    lunch: "Repas de midi", "Lunch";
    trip_minutes: "Durée (minutes)", "Length (minutes)";
    trip_days: "Jours", "Days";
    weekdays: "Lun–ven", "Mon–Fri";
    every_day: "Tous", "All";
    choose: "choisir", "choose";
    none: "aucun", "none";
    alerts_tip: "Une notification avant la pluie, pour le lieu choisi.", "A notification before the rain, for the selected place.";
    level_tip: "La force de pluie minimale pour t'alerter.", "How strong the rain has to be to alert you.";
    lead_tip: "Quand envoyer l'alerte confirmée. Les nuages en approche sont annoncés plus tôt.", "When to send the confirmed alert. Approaching clouds are told earlier.";
    approach_tip: "Prévient aussi quand la pluie n'est pas sûre, avec « Peut-être ». Plus tôt, mais parfois à tort.", "Also tells you when rain is not certain, with \"Maybe\". Earlier, but sometimes wrong.";
    ending_tip: "Prévient quand la pluie va s'arrêter.", "Tells you when the rain is about to stop.";
    snow_hail_tip: "Annonce aussi la neige et la grêle, parfois des heures avant.", "Also tells of snow and hail, sometimes hours ahead.";
    warnings_tip: "Les vigilances de Météo-France pour ton département : orages, vent, crues…", "Météo-France warnings for your department: storms, wind, floods…";
    trips_tip: "Prévient avant tes départs s'il doit pleuvoir, avec le meilleur moment pour partir.", "Tells you before you leave if rain is coming, with the best time to go.";
    score_tip: "Les pluies annoncées et les fausses alertes, comptées à cet endroit.", "Rain foretold and false alarms, counted at this place.";
    night_tip: "Aucune alerte la nuit, sauf pour tes trajets.", "No alerts at night, except for your trips.";
    sound_tip: "Un bruit de pluie, plus fort si la pluie est forte. Coupé, les notifications sont muettes.", "The sound of rain, louder when it is heavy. When off, notifications are silent.";
    startup_tip: "Ouvre le widget quand tu allumes le PC.", "Opens the widget when you turn on the PC.";
    updates_tip: "Signale les nouvelles versions. Rien ne s'installe sans ton clic.", "Points out new versions. Nothing is installed until you click.";
    language_tip: "La langue du widget et des notifications.", "The language of the widget and its notifications.";
    test_tip: "Envoie une fausse alerte pour voir si elle s'affiche bien.", "Sends a made-up alert to check that it shows up.";
    trips_help: "Mets l'adresse de ton domicile et de ton travail, puis tes heures de départ, de repas et de sortie. S'il doit pleuvoir, une notification te prévient dans la demi-heure avant. Clique sur une heure pour l'activer.", "Give the addresses of your home and work, then when you leave, have lunch and finish. If rain is coming, a notification tells you in the half hour before. Click a time to turn it on.";
    pick_home: "Choisis l'adresse de la maison", "Choose the address of your home";
    pick_work: "Choisis l'adresse du travail", "Choose the address of your work";
    score: "Fiabilité ici", "Reliability here";
    score_help: "Prévisions faites 30 min à l'avance, comparées à ce que le radar montre ensuite ici. Dix minutes d'écart comptent comme juste. Le radar se juge un peu lui-même : son score est flatteur.", "Forecasts made 30 min ahead, compared with what the radar then shows here. Ten minutes early or late counts as right. The radar partly judges itself, which flatters its score.";
    this_widget: "Ce widget", "This widget";
    caught: "pluie annoncée", "rain foretold";
    false_alarms: "fausses alertes", "false alarms";
    show: "Afficher ou ranger le widget", "Show or put away the widget";
    updates: "Chercher les mises à jour", "Look for updates";
    updating: "Téléchargement de la mise à jour…", "Downloading the update…";
    update_failed: "Mise à jour impossible, réessaie plus tard", "Update failed, try again later";
    install: "Installer", "Install";
    startup: "Lancer avec Windows", "Start with Windows";
    language: "Langue", "Language";
    test: "Tester la notification", "Test the notification";
    test_body: "Ceci est un essai : les notifications fonctionnent.", "This is a test: notifications work.";
    refresh: "Actualiser", "Refresh";
    places: "Mes lieux…", "My places…";
    use_position: "Utiliser ma position", "Use my position";
    compact: "Mode compact", "Compact mode";
    quit: "Quitter", "Quit";
}

fn fall(form: Form, level: u8) -> &'static str {
    match (form, level) {
        (Form::Hail, _) => t("Risque de grêle", "Risk of hail"),
        (Form::Sleet, _) => t("Pluie et neige mêlées", "Sleet"),
        (Form::Snow, 4..) => t("Neige forte", "Heavy snow"),
        (Form::Snow, 3) => t("Neige modérée", "Moderate snow"),
        (Form::Snow, _) => t("Neige faible", "Light snow"),
        (_, 4..) => t("Pluie forte", "Heavy rain"),
        (_, 3) => t("Pluie modérée", "Moderate rain"),
        _ => t("Pluie faible", "Light rain"),
    }
}
fn noun(form: Form) -> &'static str {
    match form {
        Form::Rain => t("Pluie", "Rain"),
        Form::Sleet => t("Pluie et neige", "Sleet"),
        Form::Snow => t("Neige", "Snow"),
        Form::Hail => t("Grêle possible", "Possible hail"),
    }
}
pub fn levels() -> [&'static str; 3] {
    [t("Faible", "Light"), t("Modérée", "Moderate"), t("Forte", "Heavy")]
}

pub fn themes() -> [&'static str; 3] {
    ["Auto", t("Clair", "Light"), t("Sombre", "Dark")]
}
/// On a rainy day: it got heavier, or it eases off.
pub fn change_title(s: &State, heavier: bool, place: &str) -> String {
    format!("{} {} {} {place}", the(s.form), if heavier { t("se renforce", "is getting heavier") } else { t("faiblit", "is easing off") }, t("à", "in"))
}

pub fn title(s: &State) -> String {
    match s.kind {
        Kind::Loading => t("Un instant…", "One moment…").into(),
        Kind::Offline => t("Connexion impossible", "No connection").into(),
        Kind::Stale | Kind::NoData => t("Prévision indisponible", "No forecast").into(),
        Kind::Uncovered => t("Pas de prévision ici", "No forecast here").into(),
        Kind::Dry if s.radar_only => t("Rien en approche", "Nothing coming").into(),
        Kind::Dry => t("Pas de pluie", "No rain").into(),
        Kind::Rain if s.minutes == 0 => match s.form {
            Form::Rain => t("Il pleut", "It is raining"),
            Form::Snow => t("Il neige", "It is snowing"),
            f => noun(f),
        }.into(),
        Kind::Rain => format!("{} {} {} min", noun(s.form), t("dans", "in"), s.minutes),
    }
}
pub fn detail(s: &State) -> String {
    match s.kind {
        Kind::Loading => t("Lecture des prévisions", "Reading the forecast").into(),
        Kind::Offline => t("Nouvel essai dans une minute", "Trying again in a minute").into(),
        Kind::Stale if s.radar_only => t("Images radar trop anciennes", "Radar pictures are too old").into(),
        Kind::Stale => t("Météo-France ne publie plus rien de récent", "Nothing recent from Météo-France").into(),
        Kind::NoData if s.radar_only => t("Pluie autour, direction encore inconnue", "Rain around, direction not known yet").into(),
        Kind::NoData => t("Pas de données radar", "No radar data").into(),
        Kind::Uncovered => t("Aucun radar ne couvre ce lieu", "No radar covers this place").into(),
        Kind::Dry if s.radar_only => t("D'après le radar, pour l'heure qui vient", "From the radar, for the hour to come").into(),
        Kind::Dry => format!("{} {}", t("Temps sec jusqu'à", "Dry until"), clock(s.until.unwrap_or(0))),
        Kind::Rain => {
            let from = if s.minutes > 0 { format!(" {} {}", t("dès", "from"), clock(s.from)) } else { String::new() };
            let until = s.until.map_or(String::new(), |u| format!(" {} {}", t("jusqu'à", "until"), clock(u)));
            format!("{}{from}{until}{}", fall(s.form, s.level), if s.radar_only { t(" (radar seul)", " (radar only)") } else { "" })
        }
    }
}
/// One word or two for a list of places.
pub fn short(s: &State) -> String {
    match s.kind {
        Kind::Loading => "…".into(),
        Kind::Dry => t("sec", "dry").into(),
        Kind::Rain if s.minutes == 0 => noun(s.form).to_lowercase(),
        Kind::Rain if english() => format!("in {} min", s.minutes),
        Kind::Rain => format!("dans {} min", s.minutes),
        _ => "–".into(),
    }
}
/// "La pluie", "la neige": what is falling, as the subject of a sentence.
fn the(form: Form) -> &'static str {
    match form {
        Form::Snow => t("La neige", "The snow"),
        Form::Hail => t("L'averse", "The shower"),
        _ => t("La pluie", "The rain"),
    }
}
pub fn worse_title(s: &State, place: &str) -> String {
    let what = if s.form == Form::Snow { t("Neige plus forte que prévu", "Heavier snow than expected") } else { t("Pluie plus forte que prévu", "Heavier rain than expected") };
    format!("{what} {} {place}", t("à", "in"))
}
pub fn turned_title(s: &State, place: &str) -> String {
    let what = match s.form {
        Form::Rain => t("Pluie plus forte que prévu", "Heavier rain than expected"),
        Form::Hail => t("Attention, risque de grêle", "Careful, risk of hail"),
        _ => t("La pluie tourne à la neige", "The rain is turning to snow"),
    };
    format!("{what} {} {place}", t("à", "in"))
}
pub fn ending_title(s: &State, now: i64, place: &str) -> String {
    let m = (s.until.unwrap_or(now) - now + 59) / 60;
    format!("{} {} {m} min {} {place}", the(s.form), t("s'arrête dans", "stops in"), t("à", "in"))
}
/// `back`: when it starts again; `known`: how far the forecast goes.
pub fn ending_body(until: i64, back: Option<i64>, known: i64) -> String {
    match back {
        Some(b) if english() => format!("Break from {} to {}", clock(until), clock(b)),
        Some(b) => format!("Accalmie de {} à {}", clock(until), clock(b)),
        None => format!("{} {}", t("Puis sec au moins jusqu'à", "Then dry at least until"), clock(known)),
    }
}
pub fn trip_title(form: Form, trip: usize, depart: i64) -> String {
    format!("{} {} {}", noun(form), match trip { 1 => t("sur ton retour de", "on your way back at"), 2 => t("pour ton repas de", "for your lunch at"), _ => t("sur ton trajet de", "on your trip at") }, clock(depart))
}
pub fn trip_body(a: Advice, depart: i64) -> String {
    match a {
        Advice::Shift(m) => {
            let at = clock(depart + m * 60);
            let n = m.abs();
            match (english(), m < 0) {
                (false, true) => format!("Pars {n} min plus tôt, à {at}, pour rester au sec"),
                (false, false) => format!("Attends {n} min : en partant à {at} tu restes au sec"),
                (true, true) => format!("Leave {n} min earlier, at {at}, to stay dry"),
                (true, false) => format!("Wait {n} min: leaving at {at} keeps you dry"),
            }
        }
        Advice::Wet => t("Pas de moment sec proche : prends de quoi te couvrir", "No dry moment close by: take a coat").into(),
    }
}
pub fn since(at: i64) -> String {
    let l = local(at);
    format!("{} {}", t("Depuis le", "Since"), if english() { format!("{:04}-{:02}-{:02}", l.wYear, l.wMonth, l.wDay) } else { format!("{:02}/{:02}/{:04}", l.wDay, l.wMonth, l.wYear) })
}
pub fn alert(s: &State, place: &str) -> String {
    format!("{} {} {place}", title(s), t("à", "in"))
}
/// The body of an alert: from when to when, how hard, the wind, and how sure it is.
pub fn alert_body(s: &State, w: Option<&Weather>, v: &Votes, near: Option<&Nearest>) -> String {
    let mut d = detail(s);
    if let Some(n) = near.filter(|_| s.minutes > 3) {
        d += &format!("\n{}", clouds(n));
    }
    if let Some(w) = w.filter(|w| w.wind.0 >= 3.0) {
        d += &format!("\n{} {} km/h", t("Vent", "Wind"), w.wind.0.round() as i32);
        if w.gust > w.wind.0 + 5.0 {
            d += &format!(", {} {} km/h", t("rafales", "gusts"), w.gust.round() as i32);
        }
    }
    let (yes, all) = v.count();
    if all > 1 && yes > 0 {
        d += &if english() { format!("\n{yes} of {all} sources agree") } else { format!("\n{yes} source{} sur {all} d'accord", if yes > 1 { "s" } else { "" }) };
    }
    d
}
pub fn test_title(place: &str) -> String {
    if english() { format!("Rain in 15 min in {place}") } else { format!("Pluie dans 15 min à {place}") }
}

pub fn moment(clock: &str, minutes: i32, forecast: bool) -> String {
    match minutes {
        0 => format!("{clock}  {}", now()),
        m if forecast => format!("{clock}  {}, +{m} min", t("estimé", "estimate")),
        m if english() => format!("{clock}  {} min ago", -m),
        m => format!("{clock}  il y a {} min", -m),
    }
}

fn side(bearing: usize) -> &'static str {
    if english() {
        ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"][bearing % 8]
    } else {
        ["au nord", "au nord-est", "à l'est", "au sud-est", "au sud", "au sud-ouest", "à l'ouest", "au nord-ouest"][bearing % 8]
    }
}
fn how(speed: Option<f32>) -> String {
    match speed {
        Some(v) if v > 8.0 => format!(", {} {} km/h", t("approche à", "coming at"), v.round() as i32),
        Some(v) if v < -8.0 => t(", s'éloigne", ", moving away").into(),
        Some(_) => t(", passe à côté", ", passing by").into(),
        None => String::new(),
    }
}
/// Rain from afar, and about when it gets here. Beyond two hours the radar alone is a poor guide:
/// the hour is then that of the forecast, and only if both roughly agree.
pub fn front(f: &Front, hours: &[Hour], now: i64) -> String {
    let km = (f.near.km - f.near.speed.unwrap_or(0.0).max(0.0) * (now - f.t) as f32 / 3600.0).max(0.0);
    let km = (km / 10.0).round() as i32 * 10;
    let what = if f.area >= 10_000.0 { t("Front pluvieux", "Rain front") } else { t("Zone de pluie", "Area of rain") };
    let when = f.eta.and_then(|e| {
        if e - now <= 7200 {
            let e = e.max(now);
            return Some(clock((e + 300).div_euclid(600) * 600));
        }
        let h = hours.iter().find(|h| h.t + 3600 > now && h.mm >= 0.1)?;
        ((h.t - e).abs() <= 3 * 3600).then(|| hour(local(h.t).wHour))
    });
    let how = when.map_or_else(|| how(f.near.speed), |w| format!(", {} {w}", t("ici vers", "here around")));
    if english() { format!("{what} {km} km {}{how}", side(f.near.bearing)) } else { format!("{what} à {km} km {}{how}", side(f.near.bearing)) }
}
/// Rain that may come: about when, then from where and how fast.
pub fn coming_title(form: Form, at: i64, place: &str) -> String {
    format!("{} {} {} {place}", if form == Form::Snow { t("Peut-être de la neige vers", "Maybe snow around") } else { t("Peut-être de la pluie vers", "Maybe rain around") }, clock((at + 150).div_euclid(300) * 300), t("à", "in"))
}
pub fn coming_body(near: Option<&Nearest>, form: Form, level: u8) -> String {
    let what = fall(form, level);
    near.map_or(what.to_string(), |n| format!("{}\n{what}", clouds(n)))
}
/// Where the clouds are, and how fast they come.
pub fn clouds(n: &Nearest) -> String {
    let km = n.km.round().max(1.0) as i32;
    let speed = n.speed.map_or(String::new(), |v| format!(", {} km/h", v.round() as i32));
    if english() { format!("Clouds coming: {km} km {}{speed}", side(n.bearing)) } else { format!("Des nuages approchent : {km} km {}{speed}", side(n.bearing)) }
}
pub fn nearest(n: Option<&Nearest>) -> String {
    let Some(n) = n else { return t("Aucune pluie détectée à moins de 200 km", "No rain detected within 200 km").into() };
    if n.km < 3.0 {
        return t("Pluie au-dessus de toi", "Rain right above you").into();
    }
    let (side, how) = (side(n.bearing), how(n.speed));
    let km = n.km.round() as i32;
    if english() { format!("Rain {km} km {side}{how}") } else { format!("Pluie à {km} km {side}{how}") }
}

pub fn conditions(w: &Weather) -> String {
    let mut s = if english() {
        match w.sky {
            Sky::Sun => "Sunny",
            Sky::Night => "Clear",
            Sky::Part | Sky::PartNight => "Partly cloudy",
            Sky::Cloud => "Overcast",
            Sky::Fog => "Fog",
            Sky::Shower => "Showers",
            Sky::Rain => "Rain",
            Sky::Snow => "Snow",
            Sky::Storm => "Thunderstorm",
        }.to_string()
    } else {
        w.desc.clone()
    };
    let mut add = |x: String| {
        if !s.is_empty() {
            s += " · ";
        }
        s += &x;
    };
    if let (Some(f), Some(t0)) = (w.feels, w.temp) {
        if f.round() != t0.round() {
            add(format!("{} {}°", t("ressenti", "feels like"), degrees(f)));
        }
    }
    if w.wind.0 < 3.0 {
        add(t("sans vent", "no wind").into());
    } else {
        // French says O for west.
        let from = if english() { w.wind.1.replace('O', "W") } else { w.wind.1.clone() };
        add(format!("{} {} km/h {from}", t("vent", "wind"), w.wind.0.round() as i32).trim_end().into());
    }
    if w.gust > w.wind.0 + 5.0 {
        s += &format!(" · {} {}", t("rafales", "gusts"), w.gust.round() as i32);
    }
    s
}
/// What the radar makes of the exact spot.
pub fn spot(s: Option<&Spell>, form: Form, now: i64) -> String {
    let Some(s) = s else { return t("Radar ici : rien dans l'heure", "Radar here: nothing within the hour").into() };
    let head = t("Radar ici : ", "Radar here: ");
    let what = fall(form, s.level).to_lowercase();
    match s.until {
        Some(u) if s.from <= now => format!("{head}{what} {} {}", t("jusqu'à", "until"), clock(u)),
        Some(u) if english() => format!("{head}{what} from {} to {}", clock(s.from), clock(u)),
        Some(u) => format!("{head}{what} de {} à {}", clock(s.from), clock(u)),
        None if s.from <= now => format!("{head}{what}{}", t(", plus d'une heure", ", over an hour")),
        None => format!("{head}{what} {} {}", t("dès", "from"), clock(s.from)),
    }
}
/// Whether the sources agree.
pub fn agreement(v: &Votes) -> String {
    let names = ["Météo-France", "radar", t("radar DWD", "DWD radar"), "AROME", "ICON"];
    let side = |wet: bool| names.iter().zip(v.all()).filter(|n| n.1 == Some(wet)).map(|n| *n.0).collect::<Vec<_>>().join(", ");
    let (yes, all) = v.count();
    match () {
        _ if all < 2 => String::new(),
        // All their names would not fit.
        _ if all > 3 && (yes == 0 || yes == all) => format!("{} {all} {}", t("Confirmé par", "Confirmed by"), t("sources", "sources")),
        _ if yes == 0 || yes == all => format!("{} {all} {} : {}", t("Confirmé par", "Confirmed by"), t("sources", "sources"), side(yes > 0)).replace(" :", t(" :", ":")),
        _ if english() => format!("Wet: {} · dry: {}", side(true), side(false)),
        _ => format!("Pluie : {} · sec : {}", side(true), side(false)),
    }
}
/// Snow or hail in the hours to come.
pub fn ahead_title(form: Form, place: &str) -> String {
    format!("{} {} {place}", match form { Form::Hail => t("Risque de grêle", "Risk of hail"), _ => t("Neige prévue", "Snow expected") }, t("à", "in"))
}
pub fn ahead_body(from: i64, now: i64) -> String {
    let l = local(from);
    let day_name = if l.wDay != local(now).wDay { t("demain ", "tomorrow ") } else { "" };
    format!("{} {day_name}{}", t("Vers", "Around"), hour(l.wHour))
}
/// The next rain in the hourly forecast: when, how much, with what wind.
pub fn outlook(w: &Weather, now: i64) -> String {
    let h = &w.hours;
    let Some(i) = h.iter().position(|h| h.t + 3600 > now && h.mm >= 0.1) else {
        let days = h.last().map_or(0, |l| (l.t - now) / 86_400);
        return if days < 1 { String::new() } else if english() { format!("No rain forecast for {days} days") } else { format!("Aucune pluie prévue sur {days} jours") };
    };
    let n = h[i..].iter().take_while(|h| h.mm >= 0.1).count();
    let run = &h[i..i + n];
    let (from, last) = (local(run[0].t), run[n - 1].t);
    // Rain given for an hour falls within that hour.
    let to = h.get(i + n).map_or(last + 3600, |h| h.t);
    let far = if from.wDay != local(now).wDay { format!("{}, ", day(from.wDayOfWeek, from.wDay)) } else { String::new() };
    let end = local(to);
    let mm: f32 = run.iter().map(|h| h.mm).sum();
    let wind = run.iter().map(|h| h.wind).fold(0.0, f32::max);
    let gust = run.iter().map(|h| h.gust).fold(0.0, f32::max);
    let mut s = format!("{}{far}{}–{} · {}", t("Prévu : ", "Forecast: "), hour(from.wHour), hour(end.wHour), water(mm));
    s += &format!(" · {} {} km/h", t("vent", "wind"), if gust > wind { format!("{}–{}", wind.round(), gust.round()) } else { wind.round().to_string() });
    s
}
/// Without the "-0" that rounding can give.
pub fn degrees(v: f32) -> i32 {
    v.round() as i32
}
pub fn water(mm: f32) -> String {
    if mm >= 10.0 {
        return format!("{} mm", mm.round() as i32);
    }
    let s = format!("{mm:.1} mm");
    if english() { s } else { s.replace('.', ",") }
}
pub fn hour(h: u16) -> String {
    if english() { format!("{h:02}:00") } else { format!("{h} h") }
}
pub fn day(week: u16, day: u16) -> String {
    let w = week as usize % 7;
    let n = if english() { ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][w] } else { ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."][w] };
    format!("{n} {day}")
}

fn phenomenon(id: usize) -> &'static str {
    match id {
        1 => t("vent violent", "strong wind"),
        2 => t("pluie-inondation", "rain and flooding"),
        3 => t("orages", "thunderstorms"),
        4 => t("crues", "river floods"),
        5 => t("neige-verglas", "snow and ice"),
        6 => t("canicule", "heatwave"),
        7 => t("grand froid", "extreme cold"),
        8 => t("avalanches", "avalanches"),
        _ => t("vagues-submersion", "coastal flooding"),
    }
}
/// The worst warnings in one line.
pub fn warning(list: &[(usize, u8)]) -> String {
    let Some(worst) = list.first().map(|w| w.1) else { return String::new() };
    let what: Vec<_> = list.iter().filter(|w| w.1 == worst).map(|w| phenomenon(w.0)).collect();
    let c = match worst {
        2 => t("Vigilance jaune", "Yellow warning"),
        3 => t("Vigilance orange", "Orange warning"),
        _ => t("Vigilance rouge", "Red warning"),
    };
    format!("{c}{} {}", t(" :", ":"), what.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    // One test only: the language is shared by the whole process.
    #[test]
    fn wording() {
        let s = State { minutes: 12, level: 3, from: 0, until: Some(600), ..State::of(Kind::Rain) };
        assert_eq!(title(&s), "Pluie dans 12 min");
        assert!(detail(&s).starts_with("Pluie modérée dès ") && detail(&s).contains(" jusqu'à "));
        assert_eq!(water(3.24), "3,2 mm");
        assert_eq!(degrees(-0.4), 0);
        assert_eq!(warning(&[(3, 3), (1, 3), (5, 2)]), "Vigilance orange : orages, vent violent");
        let n = Nearest { km: 82.0, bearing: 6, speed: Some(45.0) };
        assert_eq!(nearest(Some(&n)), "Pluie à 82 km à l'ouest, approche à 45 km/h");
        assert_eq!(coming_body(Some(&n), Form::Rain, 3), "Des nuages approchent : 82 km à l'ouest, 45 km/h\nPluie modérée");
        assert!(coming_title(Form::Rain, 0, "Paris").starts_with("Peut-être de la pluie vers "));
        let snow = State { form: Form::Snow, ..s };
        assert_eq!(title(&snow), "Neige dans 12 min");
        assert_eq!(title(&State { minutes: 0, ..snow }), "Il neige");
        assert_eq!(title(&State { form: Form::Hail, ..s }), "Grêle possible dans 12 min");
        let v = |official, radar, model| Votes { official, radar, model, ..Default::default() };
        assert_eq!(agreement(&v(Some(true), Some(true), Some(true))), "Confirmé par 3 sources : Météo-France, radar, ICON");
        assert_eq!(agreement(&v(Some(false), Some(true), Some(false))), "Pluie : radar · sec : Météo-France, ICON");
        assert_eq!(agreement(&v(None, None, Some(true))), "");
        assert!(alert_body(&s, None, &v(Some(true), None, Some(false)), None).ends_with("\n1 source sur 2 d'accord"));
        assert_eq!(ending_title(&State { minutes: 0, ..s }, 100, "Paris"), "La pluie s'arrête dans 9 min à Paris");
        assert!(ending_body(600, Some(1800), 0).starts_with("Accalmie de "));
        assert_eq!(turned_title(&State { form: Form::Hail, ..s }, "Paris"), "Attention, risque de grêle à Paris");
        assert!(trip_body(Advice::Shift(-10), 3600).starts_with("Pars 10 min plus tôt, à "));
        set_english(true);
        assert_eq!(agreement(&v(Some(false), None, Some(false))), "Confirmed by 2 sources: Météo-France, ICON");
        assert_eq!(title(&s), "Rain in 12 min");
        assert_eq!(alert(&s, "Paris"), "Rain in 12 min in Paris");
        assert_eq!(nearest(Some(&n)), "Rain 82 km west, coming at 45 km/h");
        assert_eq!(warning(&[(6, 4)]), "Red warning: heatwave");
        assert_eq!(moment("12:00", -9, false), "12:00  9 min ago");
        set_english(false);
    }
}
