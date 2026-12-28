package quipuembed

import (
	"context"
	"errors"
	"fmt"
)

// Code says why something was not done. The codes are those of the JavaScript wrapper.
type Code string

// Why an operation failed.
const (
	CodeState    Code = "state"    // the stored record is damaged
	CodeNewer    Code = "newer"    // a newer core wrote the record: leave it as it is and take a core that fits
	CodeContract Code = "contract" // this package does not work with this core
	CodeAnswer   Code = "answer"   // the reply of the model is not what was asked for
	CodeTimeout  Code = "timeout"  // out of time, by the limit or by the deadline of the caller
	CodeAborted  Code = "aborted"  // the context was cancelled
	CodeConflict Code = "conflict" // someone else wrote the record first, three times over
	CodeStore    Code = "store"    // the Store failed
	CodeModel    Code = "model"    // the Model failed
	CodeCore     Code = "core"     // the WebAssembly core failed
	CodeInput    Code = "input"    // a wrong argument
	// The core is too old for this call; no note was changed.
	CodeUnsupported Code = "unsupported"
)

// Why one change was refused. A change made by hand returns the reason as the code of its error.
const (
	CodeQuote     Code = "quote"
	CodeID        Code = "id"
	CodeText      Code = "text"
	CodeLong      Code = "long"
	CodeSecret    Code = "secret"
	CodeKnown     Code = "known"
	CodeForgotten Code = "forgotten"
	CodeFull      Code = "full"
	CodeShape     Code = "shape"
	CodeStale     Code = "stale"
	CodeDate      Code = "date" // only of an imported note
)

// Why one change was not undone; CodeFull is the third reason.
const (
	CodeChanged Code = "changed"
	CodeGone    Code = "gone"
)

// Error is what every failure of this package is. The package never puts the text of a note,
// a message or an answer into it.
type Error struct {
	Code   Code
	Detail string
	Err    error // what the store, the model or the core returned, for the log of the app
}

func (e *Error) Error() string {
	text := "quipuembed: " + string(e.Code)
	if e.Detail != "" {
		text += " (" + e.Detail + ")"
	}
	if e.Err != nil {
		text += ": " + e.Err.Error()
	}
	return text
}

// Unwrap gives the cause.
func (e *Error) Unwrap() error { return e.Err }

// CodeOf reads the code of an error: empty for nil, CodeCore for an error of another kind.
func CodeOf(err error) Code {
	if err == nil {
		return ""
	}
	var ours *Error
	if errors.As(err, &ours) {
		return ours.Code
	}
	return CodeCore
}

// isFailure tells the codes that an operation may fail with from the reasons of a refusal.
func isFailure(code Code) bool {
	switch code {
	case CodeState, CodeNewer, CodeContract, CodeAnswer, CodeTimeout, CodeAborted, CodeConflict,
		CodeStore, CodeModel, CodeCore, CodeInput, CodeUnsupported:
		return true
	}
	return false
}

// coreCode reads the code the core sent. One this version does not know is CodeCore.
func coreCode(sent any) Code {
	text, _ := sent.(string)
	switch code := Code(text); code {
	case CodeQuote, CodeID, CodeText, CodeLong, CodeSecret, CodeKnown, CodeForgotten, CodeFull,
		CodeShape, CodeStale, CodeDate:
		return code
	default:
		if isFailure(code) {
			return code
		}
		return CodeCore
	}
}

// outcome is the Err of a Recall or a Learn: always one of the failures, never a refusal.
func outcome(err error) error {
	if err == nil || isFailure(CodeOf(err)) {
		return err
	}
	return &Error{Code: CodeCore, Err: err}
}

func badInput(detail string) *Error {
	return &Error{Code: CodeInput, Detail: detail}
}

// stopped is the error of a call whose context is done; it wraps the error of the context.
func stopped(cause error) *Error {
	if errors.Is(cause, context.DeadlineExceeded) {
		return &Error{Code: CodeTimeout, Err: cause}
	}
	return &Error{Code: CodeAborted, Err: cause}
}

// failed gives the failure of a store or a model its code: that of the context when it is done,
// because the call was then stopped and did not fail by itself.
func failed(ctx context.Context, code Code, cause error) *Error {
	done := ctx.Err()
	if done == nil {
		return &Error{Code: code, Err: cause}
	}
	failure := stopped(done)
	if errors.Is(cause, done) {
		failure.Err = cause
	} else {
		failure.Err = fmt.Errorf("%w: %w", done, cause)
	}
	return failure
}

// panicked names the type of a panic only: its value may hold a note or a message.
func panicked(value any) error {
	return fmt.Errorf("panic of type %T", value)
}

// guard runs a call of the app's code, so that its error or its panic gets the code. A caller
// that has stopped waiting gets no further call of its store or model.
func guard[T any](ctx context.Context, code Code, call func() (T, error)) (value T, err error) {
	if done := ctx.Err(); done != nil {
		return value, stopped(done)
	}
	defer func() {
		if recovered := recover(); recovered != nil {
			err = failed(ctx, code, panicked(recovered))
		}
	}()
	value, err = call()
	if err != nil {
		var none T
		return none, failed(ctx, code, err)
	}
	return value, nil
}
