package apiclient

func allRemainingAreKnownBools(rest string) bool {
	if rest == "" {
		return true
	}
	for _, r := range rest {
		s := "-" + string(r)
		if !isKnownBoolFlag(s) && !isSkippedBoolShortFlag(s) {
			return false
		}
	}
	return true
}

func isKnownBoolFlag(flag string) bool {
	switch flag {
	case "-I", "-G", "-L", "-k":
		return true
	default:
		return false
	}
}

func isSkippedBoolShortFlag(flag string) bool {
	switch flag {
	case "-s", "-S", "-v", "-i", "-f", "-N", "-O", "-4", "-6", "-q", "-g":
		return true
	default:
		return false
	}
}

func isSecretSkippedFlag(flag string) bool {
	switch flag {
	case "-U", "--proxy-user", "--pass", "--proxy-pass", "--tlspassword":
		return true
	default:
		return false
	}
}

func isOutputUploadFlag(flag string) bool {
	switch flag {
	case "-o", "--output", "-O", "--remote-name", "-T", "--upload-file":
		return true
	default:
		return false
	}
}

func isSkippedValueShortFlag(flag string) bool {
	switch flag {
	case "-o", "-T", "-E", "-w", "-x", "-U", "-K", "-c", "-D", "-r", "-z":
		return true
	default:
		return false
	}
}

func isSkippedValueLongFlag(flag string) bool {
	switch flag {
	case "--output", "--upload-file", "--cert", "--key", "--cacert", "--capath",
		"--retry", "--retry-delay", "--retry-max-time", "--write-out",
		"--connect-timeout", "--proxy", "--proxy-user", "--resolve",
		"--interface", "--limit-rate", "--config", "--cookie-jar",
		"--dump-header", "--range", "--unix-socket", "--aws-sigv4",
		"--keepalive-time", "--max-redirs", "--noproxy", "--pinnedpubkey",
		"--proxy-header", "--time-cond", "--trace", "--trace-ascii",
		"--trace-config", "--variable", "--expand-data", "--expand-data-raw",
		"--expand-data-binary", "--expand-data-urlencode", "--expand-url-query",
		"--pass", "--proxy-pass", "--tlspassword", "--tlsuser", "--ciphers",
		"--connect-to":
		return true
	default:
		return false
	}
}

func lookupValueFlag(flag string) (string, bool) {
	if spec, ok := lookupDataFlag(flag); ok {
		return spec, true
	}
	return lookupMetaFlag(flag)
}

func lookupDataFlag(flag string) (string, bool) {
	switch flag {
	case "-d", "--data", "--data-raw", "--data-ascii":
		return curlSpecData, true
	case "--data-binary":
		return curlSpecDataBinary, true
	case "--data-urlencode":
		return curlSpecDataURLEncode, true
	case "--json":
		return curlSpecJSON, true
	case "--url-query":
		return curlSpecURLQuery, true
	case "-F", "--form", "--form-string":
		return curlSpecForm, true
	default:
		return "", false
	}
}

func lookupMetaFlag(flag string) (string, bool) {
	switch flag {
	case "-X", "--request":
		return curlSpecMethod, true
	case "-H", "--header":
		return curlSpecHeader, true
	case "-u", "--user":
		return curlSpecUser, true
	case "--oauth2-bearer":
		return curlSpecBearerFlag, true
	case "-b", "--cookie":
		return curlSpecCookie, true
	case "-A", "--user-agent":
		return curlSpecUserAgent, true
	case "-e", "--referer":
		return curlSpecReferer, true
	case "-m", "--max-time":
		return curlSpecMaxTime, true
	case "--url":
		return curlSpecURL, true
	default:
		return "", false
	}
}
