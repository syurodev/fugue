package redact

// SecretKeyPattern is the pattern behind SecretKey, for the vectors the Rust port reads.
func SecretKeyPattern() string { return secretKey.String() }
