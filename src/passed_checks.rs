pub type CheckKey = [u8; 32];

#[doc = "Keeps passed feature checks between opens of a packed dictionary."]
#[doc = ""]
#[doc = "# Safety"]
#[doc = ""]
#[doc = "`load` must return only bytes that `store` received under the same key, unchanged."]
#[doc = "Records are read without further checks on the strength of these bytes."]
pub unsafe trait PassedChecks {
    fn load(&self, key: &CheckKey) -> Option<Vec<u8>>;

    fn store(&self, key: &CheckKey, passed: &[u8]);
}
