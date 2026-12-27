package quipuembed

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"slices"
)

// The contracts this package works with: docs/DESIGN.md, "The promise". 0 is a core from before
// 0.2.0.
const (
	oldestContract = 0
	newestContract = 1
)

// CoreVersion is what the core is. It may take over from another one, or come back, when Reads has
// every record format saved so far.
type CoreVersion struct {
	Version  string // empty for a core from before 0.2.0, which has contract 0
	Contract int
	Reads    []int // the record formats it reads
	Writes   int   // the record format it writes
}

var plainVersion = regexp.MustCompile(`^[0-9.]+$`)

// Version tells what the core is. A core this package does not work with is the error CodeContract.
// Once known, the answer needs no call of the core: it comes also when ctx is done and after Close.
func (m *Memory) Version(ctx context.Context) (CoreVersion, error) {
	known := m.version.Load()
	if known == nil {
		// Callers that come at the same time may each ask: the answer is the same.
		found, err := m.askVersion(ctx)
		if err != nil {
			return CoreVersion{}, err
		}
		m.version.Store(found)
		known = found
	}
	version := *known
	version.Reads = slices.Clone(known.Reads)
	return version, nil
}

func (m *Memory) askVersion(ctx context.Context) (*CoreVersion, error) {
	data, err := m.core.call(ctx, []byte(`{"do":"version"}`), callLimit)
	if err != nil {
		return nil, coreFailed(err)
	}
	var head struct {
		replyHead
		Contract int `json:"contract"`
		Version  any `json:"version"`
	}
	if json.Unmarshal(data, &head) != nil {
		return nil, wrongReply()
	}
	// A core from before 0.2.0 does not know the call.
	if !head.OK && head.Error == string(CodeInput) {
		return &CoreVersion{Contract: 0, Reads: []int{1}, Writes: 1}, nil
	}
	if !head.OK || head.Contract < 1 {
		return nil, wrongReply()
	}
	// First of all: with another contract the rest of the reply may be anything.
	if head.Contract > newestContract {
		name := "the core"
		if version, _ := head.Version.(string); plainVersion.MatchString(version) {
			name += " " + version
		}
		return nil, &Error{Code: CodeContract, Detail: fmt.Sprintf(
			"%s has contract %d, this package takes %d to %d",
			name, head.Contract, oldestContract, newestContract)}
	}
	var found CoreVersion
	if json.Unmarshal(data, &found) != nil || found.Version == "" || found.Writes < 1 ||
		len(found.Reads) == 0 || slices.Min(found.Reads) < 1 {
		return nil, wrongReply()
	}
	return &found, nil
}

// coreFailed gives a failed call of the core its code, unless it has one.
func coreFailed(err error) error {
	var ours *Error
	if errors.As(err, &ours) {
		return err
	}
	return &Error{Code: CodeCore, Err: err}
}
