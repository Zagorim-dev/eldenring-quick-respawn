//! The covers this module draws.

/// One cover look. Codes are stored in atomics (0 is reserved for "none").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Look {
    /// The Grace light (`ps_grace`): a spark of grace, wisps, a glowing opening and sparks on the
    /// character.
    Grace = 1,
    /// The gold fog's wall in the grey-white of the Dark Souls fog walls (`ps_gate`, palette 0).
    GreyFog = 2,
    /// A fog gate's veined olive-gold smoke (`ps_gate`, palette 1).
    GoldFog = 3,
    /// The Grace light over the frozen, darkened death scene instead of black (shader c3.x = 1).
    GraceVeil = 4,
    /// A plain fade to and from black (`ps_black`), on the same lifecycle as the other looks.
    Black = 5,
}

impl Look {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 5] = [
        Self::Grace,
        Self::GreyFog,
        Self::GoldFog,
        Self::GraceVeil,
        Self::Black,
    ];

    /// The looks that play the Grace story (`ps_grace`, and `ps_grace_light` behind the wave).
    pub(crate) fn is_grace_story(self) -> bool {
        matches!(self, Self::Grace | Self::GraceVeil)
    }

    /// The atomic code (never 0).
    pub(crate) const fn code(self) -> u32 {
        self as u32
    }

    /// Inverse of [`Look::code`]; `None` for 0 and unknown codes.
    pub(crate) fn from_code(code: u32) -> Option<Self> {
        match code {
            1 => Some(Self::Grace),
            2 => Some(Self::GreyFog),
            3 => Some(Self::GoldFog),
            4 => Some(Self::GraceVeil),
            5 => Some(Self::Black),
            _ => None,
        }
    }

    /// The fogs share wall, pipeline and timing; only the palette differs.
    pub(crate) fn is_fog(self) -> bool {
        matches!(self, Self::GreyFog | Self::GoldFog)
    }

    /// The fog's palette for the shader (`gate.hlsl` c3.z): 0 grey, 1 gold.
    pub(super) fn palette(self) -> f32 {
        if self == Self::GoldFog { 1.0 } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_never_use_zero() {
        for look in Look::ALL {
            assert_ne!(look.code(), 0);
            assert_eq!(Look::from_code(look.code()), Some(look));
            assert!(!(look.is_fog() && look.is_grace_story()), "{look:?}");
        }
        assert!(!Look::Black.is_fog() && !Look::Black.is_grace_story());
        assert_eq!(Look::from_code(0), None);
        assert_eq!(Look::from_code(99), None);
        assert!(Look::GreyFog.is_fog() && Look::GoldFog.is_fog());
        assert!(Look::Grace.is_grace_story() && Look::GraceVeil.is_grace_story());
        assert_eq!(Look::GoldFog.palette(), 1.0);
        assert_eq!(Look::GreyFog.palette(), 0.0);
    }
}
