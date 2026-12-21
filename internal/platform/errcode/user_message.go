package errcode

import "errors"

// NewUser returns an Error whose message is a fixed sentence written for the user
// (a stopped session that cannot resume). The host sends it to the client as it is,
// so it must never hold vendor, filesystem or request text.
func NewUser(code Code, message string) *Error {
	return &Error{code: code, message: message, cause: nil, user: true}
}

// UserMessageOf returns the message of the first Error in err's chain that was
// written for the user (NewUser), else "".
func UserMessageOf(err error) string {
	for err != nil {
		var coded *Error
		if !errors.As(err, &coded) {
			return ""
		}
		if coded.user {
			return coded.message
		}
		err = coded.cause
	}
	return ""
}
