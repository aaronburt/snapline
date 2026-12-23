use serde_json::{json, Value};

use super::*;

const CASES: &[(&str, &str)] = &[
    ("Alpha", r#"{"Value":2,"Addition":3}"#),
    ("BlackWhite", r#"{}"#),
    ("Brightness", r#"{"Value":2}"#),
    ("Colorize", r#"{"Color":"Teal","Value":2}"#),
    ("Contrast", r#"{"Value":2}"#),
    ("Gamma", r#"{"Value":2}"#),
    ("Grayscale", r#"{"Value":0.5}"#),
    ("Hue", r#"{"Angle":20}"#),
    ("Inverse", r#"{}"#),
    (
        "MatrixColor",
        r#"{"Rr":2,"Rg":2,"Rb":2,"Ra":2,"Ro":2,"Gr":2,"Gg":2,"Gb":2,"Ga":2,"Go":2,"Br":2,"Bg":2,"Bb":2,"Ba":2,"Bo":2,"Ar":2,"Ag":2,"Ab":2,"Aa":2,"Ao":2}"#,
    ),
    ("Polaroid", r#"{}"#),
    (
        "ReplaceColor",
        r#"{"SourceColor":"Teal","AutoSourceColor":true,"TargetColor":"1, 2, 3","Threshold":4}"#,
    ),
    ("Saturation", r#"{"Value":2}"#),
    (
        "SelectiveColor",
        r#"{"LightColor":"Teal","DarkColor":"Blue","PaletteSize":4}"#,
    ),
    ("Sepia", r#"{"Value":0.5}"#),
    ("AutoCrop", r#"{"Sides":"Top, Left","Padding":3}"#),
    (
        "Canvas",
        r#"{"Margin":"1, 2, 3, 4","MarginMode":"PercentageOfCanvas","Color":"Teal"}"#,
    ),
    ("Crop", r#"{"Margin":"1, 2, 3, 4"}"#),
    ("Flip", r#"{"Horizontally":true,"Vertically":true}"#),
    (
        "ForceProportions",
        r#"{"ProportionalWidth":3,"ProportionalHeight":2,"Method":"Crop","GrowFillColor":"Teal"}"#,
    ),
    (
        "Resize",
        r#"{"Width":10,"Height":20,"Mode":"ResizeIfSmaller"}"#,
    ),
    ("Rotate", r#"{"Angle":9,"Upsize":false,"Clip":true}"#),
    ("RoundedCorners", r#"{"CornerRadius":7}"#),
    ("Scale", r#"{"WidthPercentage":50,"HeightPercentage":60}"#),
    ("Skew", r#"{"Horizontally":3,"Vertically":4}"#),
    ("Blur", r#"{"Radius":3}"#),
    ("ColorDepth", r#"{"BitsPerChannel":2}"#),
    ("EdgeDetect", r#"{}"#),
    ("Emboss", r#"{}"#),
    ("GaussianBlur", r#"{"Radius":3}"#),
    (
        "Glow",
        r#"{"Size":3,"Strength":2,"Color":"Teal","Offset":"1, 2"}"#,
    ),
    (
        "MatrixConvolution",
        r#"{"X0Y0":2,"X1Y0":3,"X2Y0":4,"X0Y1":5,"X1Y1":6,"X2Y1":7,"X0Y2":8,"X1Y2":9,"X2Y2":10,"Factor":2,"Offset":3}"#,
    ),
    ("MeanRemoval", r#"{}"#),
    (
        "Outline",
        r#"{"Size":3,"Padding":2,"Color":"Teal","OutlineOnly":true}"#,
    ),
    (
        "Pixelate",
        r#"{"Size":3,"BorderSize":1,"BorderColor":"Teal"}"#,
    ),
    (
        "RGBSplit",
        r#"{"OffsetRed":"1, 2","OffsetGreen":"3, 4","OffsetBlue":"5, 6"}"#,
    ),
    (
        "Reflection",
        r#"{"Percentage":30,"MaxAlpha":200,"MinAlpha":5,"Offset":3,"Skew":true,"SkewSize":9}"#,
    ),
    (
        "Shadow",
        r#"{"Opacity":0.5,"Size":3,"Darkness":1,"Color":"Teal","Offset":"1, 2","AutoResize":false}"#,
    ),
    ("Sharpen", r#"{}"#),
    (
        "Slice",
        r#"{"MinSliceHeight":2,"MaxSliceHeight":3,"MinSliceShift":4,"MaxSliceShift":5}"#,
    ),
    ("Smooth", r#"{}"#),
    (
        "TornEdge",
        r#"{"Depth":3,"Range":4,"Sides":"Bottom","CurvedEdges":false}"#,
    ),
    ("WaveEdge", r#"{"Depth":3,"Range":4,"Sides":"Bottom"}"#),
    ("DrawBackground", r#"{"Color":"Teal"}"#),
    (
        "DrawBackgroundImage",
        r#"{"ImageFilePath":"asset","Center":false,"Tile":true}"#,
    ),
    (
        "DrawBorder",
        r#"{"Type":"Inside","Size":3,"DashStyle":"DashDot","Color":"Teal"}"#,
    ),
    (
        "DrawCheckerboard",
        r#"{"Size":3,"Color":"Teal","Color2":"Blue"}"#,
    ),
    (
        "DrawImage",
        r#"{"ImageLocation":"asset","Placement":"BottomCenter","Offset":"1, 2","SizeMode":"AbsoluteSize","Size":"3, 4","RotateFlip":"Rotate90","Tile":true,"AutoHide":true,"CompositingMode":"SourceCopy","Opacity":50}"#,
    ),
    (
        "DrawParticles",
        r#"{"ImageFolder":"asset","ImageCount":3,"Background":true,"RandomSize":true,"RandomSizeMin":2,"RandomSizeMax":3,"RandomAngle":true,"RandomAngleMin":4,"RandomAngleMax":5,"RandomOpacity":true,"RandomOpacityMin":6,"RandomOpacityMax":7,"NoOverlap":true,"NoOverlapOffset":8,"EdgeOverlap":true}"#,
    ),
    (
        "DrawText",
        r#"{"Text":"Hi","Placement":"MiddleCenter","Offset":"1, 2","AutoHide":true,"TextFont":"Verdana, 20pt, style=Bold, Italic","TextColor":"Teal","DrawTextShadow":false,"TextShadowColor":"Teal","TextShadowOffset":"2, 2","CornerRadius":9,"Padding":"1, 2, 3, 4","DrawBorder":false,"BorderColor":"Teal","BorderSize":3,"DrawBackground":false,"BackgroundColor":"Teal"}"#,
    ),
    (
        "DrawTextEx",
        r#"{"Text":"Hi","Placement":"TopRight","Offset":"1, 2","Angle":45,"AutoHide":true,"Font":"Verdana, 20px","Color":"Teal","Outline":true,"OutlineSize":3,"OutlineColor":"Blue","Shadow":true,"ShadowOffset":"2, 2","ShadowColor":"Teal"}"#,
    ),
];

fn preset(class: &str, properties: &str) -> String {
    let mut effect: Value = serde_json::from_str(properties).expect("properties");
    effect["$type"] = json!(format!(
        "ShareX.ImageEffectsLib.{class}, ShareX.ImageEffectsLib"
    ));
    json!({ "Name": "Mine", "Effects": [effect] }).to_string()
}

fn import(class: &str, properties: &str) -> Imported {
    let asset = |path: &str| Some(format!("/local/{path}"));
    import_preset(&preset(class, properties), &asset).expect(class)
}

#[test]
fn every_sharex_property_changes_the_imported_effect() {
    for (class, properties) in CASES {
        let full: serde_json::Map<String, Value> =
            serde_json::from_str(properties).expect("properties");
        let whole = import(class, properties);
        assert_eq!(whole.skipped, Vec::<String>::new(), "{class}");
        for name in full.keys() {
            let mut without = full.clone();
            without.remove(name);
            let partial = import(class, &Value::Object(without).to_string());
            assert_ne!(partial.preset, whole.preset, "{class}.{name} was ignored");
        }
    }
}

#[test]
fn covers_every_sharex_effect() {
    let mut names: Vec<String> = CASES.iter().map(|(class, _)| effect_name(class)).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), CASES.len());
    assert_eq!(names.len(), 51);
}

#[test]
fn gradients_apply_only_when_switched_on() {
    let gradient = r#""Gradient":{"Type":"Horizontal","Colors":[{"Color":"Red","Location":0.0},{"Color":"125, 0, 0, 0","Location":100.0}]}"#;
    let off = import(
        "DrawBackground",
        &format!(r#"{{"UseGradient":false,{gradient}}}"#),
    );
    let on = import(
        "DrawBackground",
        &format!(r#"{{"UseGradient":true,{gradient}}}"#),
    );
    let text = serde_json::to_string(&on.preset).expect("json");
    assert!(text.contains(r#""direction":"horizontal""#), "{text}");
    assert!(text.contains("#0000007d"), "{text}");
    assert!(!serde_json::to_string(&off.preset)
        .expect("json")
        .contains("stops"));
}

#[test]
fn unknown_effects_and_unreachable_images_are_reported() {
    let json = r#"{"Name":"x","Effects":[
        {"$type":"ShareX.ImageEffectsLib.Mystery, X"},
        {"$type":"ShareX.ImageEffectsLib.DrawImage, X","ImageLocation":"C:\\secret.png","Enabled":false}]}"#;
    let imported = import_preset(json, &|_| None).expect("import");
    assert_eq!(imported.preset.effects.len(), 1);
    assert!(!imported.preset.effects[0].enabled);
    assert_eq!(imported.skipped.len(), 2);
    assert_eq!(import_preset("{}", &|_| None), Err(ImportError::Invalid));
    assert_eq!(
        import_preset(r#"{"Effects":[]}"#, &|_| None),
        Err(ImportError::Empty)
    );
}
