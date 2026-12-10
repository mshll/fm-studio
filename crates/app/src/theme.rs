use rune::{Color, TextStyle};

const SRGB: [f32; 256] = [
    0.0,
    0.000303527,
    0.000607054,
    0.000910581,
    0.001214108,
    0.001517635,
    0.001821162,
    0.002124689,
    0.002428216,
    0.002731743,
    0.00303527,
    0.003346536,
    0.003676507,
    0.004024717,
    0.004391442,
    0.004776953,
    0.005181517,
    0.005605392,
    0.006048833,
    0.006512091,
    0.00699541,
    0.007499032,
    0.008023193,
    0.008568126,
    0.009134059,
    0.009721217,
    0.01032982,
    0.01096009,
    0.01161225,
    0.01228649,
    0.01298303,
    0.01370208,
    0.01444384,
    0.01520851,
    0.01599629,
    0.01680738,
    0.01764195,
    0.01850022,
    0.01938236,
    0.02028856,
    0.02121901,
    0.02217388,
    0.02315337,
    0.02415763,
    0.02518686,
    0.02624122,
    0.02732089,
    0.02842604,
    0.02955683,
    0.03071344,
    0.03189603,
    0.03310477,
    0.03433981,
    0.03560131,
    0.03688945,
    0.03820437,
    0.03954624,
    0.0409152,
    0.04231141,
    0.04373503,
    0.0451862,
    0.04666509,
    0.04817182,
    0.04970657,
    0.05126946,
    0.05286065,
    0.05448028,
    0.05612849,
    0.05780543,
    0.05951124,
    0.06124605,
    0.06301002,
    0.06480327,
    0.06662594,
    0.06847817,
    0.0703601,
    0.07227185,
    0.07421357,
    0.07618538,
    0.07818742,
    0.08021982,
    0.08228271,
    0.08437621,
    0.08650046,
    0.08865559,
    0.09084171,
    0.09305896,
    0.09530747,
    0.09758735,
    0.09989873,
    0.1022417,
    0.1046165,
    0.1070231,
    0.1094617,
    0.1119324,
    0.1144354,
    0.1169707,
    0.1195384,
    0.1221388,
    0.1247718,
    0.1274377,
    0.1301365,
    0.1328683,
    0.1356333,
    0.1384316,
    0.1412633,
    0.1441285,
    0.1470273,
    0.1499598,
    0.1529262,
    0.1559265,
    0.1589608,
    0.1620294,
    0.1651322,
    0.1682694,
    0.1714411,
    0.1746474,
    0.1778884,
    0.1811642,
    0.184475,
    0.1878208,
    0.1912017,
    0.1946178,
    0.1980693,
    0.2015563,
    0.2050787,
    0.2086369,
    0.2122308,
    0.2158605,
    0.2195262,
    0.223228,
    0.2269659,
    0.23074,
    0.2345506,
    0.2383976,
    0.2422811,
    0.2462013,
    0.2501583,
    0.2541521,
    0.2581829,
    0.2622507,
    0.2663556,
    0.2704978,
    0.2746773,
    0.2788943,
    0.2831487,
    0.2874408,
    0.2917706,
    0.2961383,
    0.3005438,
    0.3049873,
    0.3094689,
    0.3139887,
    0.3185468,
    0.3231432,
    0.3277781,
    0.3324515,
    0.3371636,
    0.3419144,
    0.3467041,
    0.3515326,
    0.3564001,
    0.3613068,
    0.3662526,
    0.3712377,
    0.3762621,
    0.381326,
    0.3864294,
    0.3915725,
    0.3967552,
    0.4019778,
    0.4072402,
    0.4125426,
    0.4178851,
    0.4232677,
    0.4286905,
    0.4341536,
    0.4396572,
    0.4452012,
    0.4507858,
    0.456411,
    0.462077,
    0.4677838,
    0.4735315,
    0.4793202,
    0.4851499,
    0.4910208,
    0.496933,
    0.5028865,
    0.5088813,
    0.5149177,
    0.5209956,
    0.5271151,
    0.5332764,
    0.5394795,
    0.5457245,
    0.5520114,
    0.5583404,
    0.5647115,
    0.5711248,
    0.5775804,
    0.5840784,
    0.5906188,
    0.5972018,
    0.6038273,
    0.6104956,
    0.6172066,
    0.6239604,
    0.6307571,
    0.6375969,
    0.6444797,
    0.6514056,
    0.6583748,
    0.6653873,
    0.6724432,
    0.6795425,
    0.6866853,
    0.6938718,
    0.7011019,
    0.7083758,
    0.7156935,
    0.7230551,
    0.7304607,
    0.7379104,
    0.7454042,
    0.7529422,
    0.7605245,
    0.7681511,
    0.7758222,
    0.7835378,
    0.7912979,
    0.7991027,
    0.8069523,
    0.8148466,
    0.8227858,
    0.8307699,
    0.838799,
    0.8468732,
    0.8549926,
    0.8631572,
    0.8713671,
    0.8796224,
    0.8879231,
    0.8962694,
    0.9046612,
    0.9130987,
    0.9215819,
    0.9301109,
    0.9386857,
    0.9473065,
    0.9559734,
    0.9646862,
    0.9734453,
    0.9822506,
    0.9911021,
    1.0,
];

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color { r: SRGB[r as usize], g: SRGB[g as usize], b: SRGB[b as usize], a }
}

pub const GROUND_SRGB: [u8; 3] = [0x17, 0x18, 0x1b];
pub const GROUND: Color = rgba(GROUND_SRGB[0], GROUND_SRGB[1], GROUND_SRGB[2], 1.0);
const LANE_SRGB: [u8; 3] = [0x0f, 0x10, 0x12];

pub const LANE: Color = rgba(LANE_SRGB[0], LANE_SRGB[1], LANE_SRGB[2], 1.0);
pub const HAIRLINE: Color = rgba(0x23, 0x25, 0x29, 1.0);
pub const OUTLINE: Color = rgba(0x2c, 0x2e, 0x33, 1.0);
pub const INK_SRGB: [u8; 3] = [0xe6, 0xe7, 0xea];
pub const INK: Color = rgba(INK_SRGB[0], INK_SRGB[1], INK_SRGB[2], 1.0);
pub const INK_DIM: Color = rgba(0x9a, 0x9d, 0xa5, 1.0);
pub const INK_DISABLED: Color = rgba(0x5c, 0x5f, 0x66, 1.0);
pub const CONTROL: Color = rgba(0x25, 0x27, 0x2c, 1.0);
pub const CONTROL_HOVER: Color = rgba(0x2e, 0x31, 0x36, 1.0);
pub const CONTROL_PRESS: Color = rgba(0x38, 0x3b, 0x41, 1.0);
pub const PRIMARY: Color = INK;
pub const PRIMARY_HOVER: Color = rgba(0xf4, 0xf5, 0xf7, 1.0);
pub const PRIMARY_PRESS: Color = rgba(0xc8, 0xca, 0xce, 1.0);
pub const PRIMARY_INK: Color = GROUND;

pub const WAVE: Color = rgba(0x3f, 0xd6, 0x8a, 1.0);
pub const SELECTION: Color = rgba(0xff, 0xff, 0xff, 0.13);
pub const CENTER_LINE: Color = rgba(0x3f, 0xd6, 0x8a, 0.25);
pub const PLAYHEAD: Color = rgba(0xff, 0x5d, 0x52, 1.0);
pub const DANGER: Color = rgba(0xff, 0x8a, 0x80, 1.0);
pub const CLIP: Color = rgba(0x22, 0x25, 0x2a, 1.0);
pub const CLIP_SELECTED: Color = rgba(0x2d, 0x3a, 0x33, 1.0);
pub const FADE_SHADE: Color = rgba(0x00, 0x00, 0x00, 0.35);
pub const RECORD: Color = rgba(0xff, 0x5d, 0x52, 1.0);
pub const RECORD_ACTIVE: Color = rgba(0x5a, 0x26, 0x24, 1.0);
pub const METER_WARN: Color = rgba(0xf2, 0xb8, 0x4b, 1.0);
pub const METER_HOT: Color = RECORD;
pub const METER_TRACK: Color = rgba(0x0f, 0x10, 0x12, 1.0);
pub const SCRIM: Color = rgba(0x00, 0x00, 0x00, 0.45);
pub const PANEL: Color = rgba(0x1e, 0x20, 0x24, 1.0);
pub const HANDLE: Color = rgba(0xe6, 0xe7, 0xea, 0.75);
pub const SELECTION_EDGE: Color = rgba(0xff, 0xff, 0xff, 0.6);
pub const OVERVIEW_BG: Color = rgba(0x13, 0x14, 0x16, 1.0);
pub const WAVE_DIM: Color = rgba(0x2a, 0x9d, 0x66, 1.0);
pub const GUIDE: Color = rgba(0xff, 0xff, 0xff, 0.06);
pub const LABEL_SHADOW: Color = rgba(0x00, 0x00, 0x00, 0.85);

pub const HEAT: [[u8; 3]; 8] = [
    LANE_SRGB,
    [0x14, 0x1e, 0x5a],
    [0x24, 0x32, 0xaa],
    [0x82, 0x2d, 0xaf],
    [0xe1, 0x37, 0x2d],
    [0xf5, 0x82, 0x1e],
    [0xfa, 0xd7, 0x3c],
    [0xff, 0xfa, 0xeb],
];

pub const RADIUS: f32 = 6.0;
pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_XS: f32 = 3.0;
pub const RADIUS_SEGMENT: f32 = RADIUS - SEGMENT_PAD;
pub const PANEL_RADIUS: f32 = 10.0;
pub const CONTROL_H: f32 = 28.0;
pub const SEGMENT_PAD: f32 = 2.0;
pub const SEGMENT_H: f32 = CONTROL_H - 2.0 * SEGMENT_PAD;
pub const FIELD_H: f32 = 24.0;
pub const SMALL_CONTROL_H: f32 = 22.0;
pub const COMPACT_H: f32 = 20.0;
pub const BUTTON_PX: f32 = 10.0;
pub const DIALOG_BUTTON_PX: f32 = 12.0;
pub const DIALOG_BUTTON_MIN_W: f32 = 72.0;
pub const CHECK: f32 = 12.0;
pub const SPACE_S: f32 = 4.0;
pub const SPACE_M: f32 = 8.0;
pub const SPACE_L: f32 = 12.0;
pub const SPACE_XL: f32 = 20.0;
pub const BAR_H: f32 = 44.0;
pub const RULER_H: f32 = 24.0;
pub const STATUS_H: f32 = 26.0;
pub const WINDOW_MIN: (f32, f32) = (640.0, 360.0);
pub const OVERVIEW_H: f32 = 32.0;
pub const GUTTER_W: f32 = 32.0;

pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
pub const LABEL: TextStyle = TextStyle::new(12.0, 500.0);
pub const TITLE: TextStyle = TextStyle::new(14.0, 600.0);
pub const SMALL: TextStyle = TextStyle { features: "'tnum' 1", ..TextStyle::new(11.0, 400.0) };
pub const TIME: TextStyle = TextStyle { features: "'tnum' 1", tracking: -0.2, ..TextStyle::new(22.0, 500.0) };
pub const NUM: TextStyle = TextStyle { features: "'tnum' 1", ..TextStyle::new(12.0, 400.0) };
pub const VOLUME_LINE: Color = rgba(0xe8, 0xc9, 0x4f, 1.0);
pub const PAN_LINE: Color = rgba(0x6f, 0xa8, 0xf0, 1.0);
