//! `app_daily`'s properties (USAGE-030…USAGE-037): counts, sent only as
//! one of a few fixed ranges.

values! {
    /// How long the app was open on the last day it was open (USAGE-031).
    pub enum HoursOpen {
        UnderOne = "<1",
        OneToFour = "1-4",
        FourToEight = "4-8",
        EightPlus = "8+",
    }
}

values! {
    /// How many prompts were sent that day (USAGE-032).
    pub enum Prompts {
        Zero = "0",
        UpToTen = "1-10",
        UpToFifty = "11-50",
        UpToTwoHundred = "51-200",
        More = "201+",
    }
}

values! {
    /// Session cards across the laptop boards (USAGE-033).
    pub enum Cards {
        Zero = "0",
        UpToFive = "1-5",
        UpToTwenty = "6-20",
        UpToFifty = "21-50",
        More = "51+",
    }
}

values! {
    /// Laptop projects (USAGE-034).
    pub enum Projects {
        /// One, or none yet on a new install.
        One = "1",
        UpToFive = "2-5",
        More = "6+",
    }
}

values! {
    /// Projects on Nodus servers (USAGE-035).
    pub enum ServerProjects {
        Zero = "0",
        One = "1",
        More = "2+",
    }
}

values! {
    /// Rails, or views, across the laptop boards (USAGE-036, USAGE-037).
    pub enum Few {
        Zero = "0",
        UpToThree = "1-3",
        More = "4+",
    }
}

const HOUR_MS: u64 = 60 * 60 * 1000;

impl HoursOpen {
    /// The range `ms` of open time falls in.
    pub fn of(ms: u64) -> Self {
        match ms {
            ms if ms < HOUR_MS => Self::UnderOne,
            ms if ms < 4 * HOUR_MS => Self::OneToFour,
            ms if ms < 8 * HOUR_MS => Self::FourToEight,
            _ => Self::EightPlus,
        }
    }
}

impl Prompts {
    pub fn of(n: u64) -> Self {
        match n {
            0 => Self::Zero,
            1..=10 => Self::UpToTen,
            11..=50 => Self::UpToFifty,
            51..=200 => Self::UpToTwoHundred,
            _ => Self::More,
        }
    }
}

impl Cards {
    pub fn of(n: usize) -> Self {
        match n {
            0 => Self::Zero,
            1..=5 => Self::UpToFive,
            6..=20 => Self::UpToTwenty,
            21..=50 => Self::UpToFifty,
            _ => Self::More,
        }
    }
}

impl Projects {
    pub fn of(n: usize) -> Self {
        match n {
            0 | 1 => Self::One,
            2..=5 => Self::UpToFive,
            _ => Self::More,
        }
    }
}

impl ServerProjects {
    pub fn of(n: usize) -> Self {
        match n {
            0 => Self::Zero,
            1 => Self::One,
            _ => Self::More,
        }
    }
}

impl Few {
    pub fn of(n: usize) -> Self {
        match n {
            0 => Self::Zero,
            1..=3 => Self::UpToThree,
            _ => Self::More,
        }
    }
}

/// One `app_daily` (USAGE-030): the last day the app was open, and the app
/// as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Daily {
    /// None with no earlier day recorded: a new install, or the first day
    /// after counting was turned on.
    pub hours_open: Option<HoursOpen>,
    /// None when `hours_open` is.
    pub prompts: Option<Prompts>,
    pub cards: Cards,
    pub projects: Projects,
    pub server_projects: ServerProjects,
    pub rails: Few,
    pub views: Few,
}

impl Daily {
    /// Its properties, in the spec's order, the ones it has.
    pub(crate) fn properties(&self) -> Vec<(&'static str, &'static str)> {
        let mut properties = Vec::with_capacity(7);
        if let Some(hours) = self.hours_open {
            properties.push(("hours_open", hours.as_str()));
        }
        if let Some(prompts) = self.prompts {
            properties.push(("prompts", prompts.as_str()));
        }
        properties.extend([
            ("cards", self.cards.as_str()),
            ("projects", self.projects.as_str()),
            ("server_projects", self.server_projects.as_str()),
            ("rails", self.rails.as_str()),
            ("views", self.views.as_str()),
        ]);
        properties
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_031_037_counts_fall_in_their_ranges() {
        let hours = |h: f64| HoursOpen::of((h * HOUR_MS as f64) as u64).as_str();
        assert_eq!(
            [0.0, 0.99, 1.0, 3.99, 4.0, 7.99, 8.0, 30.0].map(hours),
            ["<1", "<1", "1-4", "1-4", "4-8", "4-8", "8+", "8+"]
        );
        assert_eq!(
            [0, 1, 10, 11, 50, 51, 200, 201, 9999].map(|n| Prompts::of(n).as_str()),
            [
                "0", "1-10", "1-10", "11-50", "11-50", "51-200", "51-200", "201+", "201+"
            ]
        );
        assert_eq!(
            [0, 1, 5, 6, 20, 21, 50, 51].map(|n| Cards::of(n).as_str()),
            ["0", "1-5", "1-5", "6-20", "6-20", "21-50", "21-50", "51+"]
        );
        assert_eq!(
            [0, 1, 2, 5, 6].map(|n| Projects::of(n).as_str()),
            ["1", "1", "2-5", "2-5", "6+"]
        );
        assert_eq!(
            [0, 1, 2, 9].map(|n| ServerProjects::of(n).as_str()),
            ["0", "1", "2+", "2+"]
        );
        assert_eq!([0, 1, 3, 4].map(|n| Few::of(n).as_str()), ["0", "1-3", "1-3", "4+"]);
    }
}
