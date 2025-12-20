use serde::Deserialize;

#[derive(Deserialize, Debug, PartialEq, Default)]
pub struct Manifest {
    pub version: u64,
    pub objects: Vec<String>,
}

#[cfg(test)]
mod tests {
    use crate::manifest::Manifest;

    #[test]
    fn deserializes() {
        let json = r#"
        {
            "nonce": 0,
            "objects": [
                "img/first.png",
                "img/second.png"
            ]
        }"#;

        let manifest: Manifest = serde_json::from_str(json).unwrap();
        assert_eq!(
            manifest,
            Manifest {
                version: 0,
                objects: vec![
                    String::from("img/first.png"),
                    String::from("img/second.png")
                ]
            }
        )
    }
}
