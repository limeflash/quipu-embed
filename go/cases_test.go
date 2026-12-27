package quipuembed_test

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

// values reads JSON keeping every number as written.
func values(t *testing.T, data []byte) any {
	t.Helper()
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	var value any
	check(t, decoder.Decode(&value))
	return value
}

// The cases of tests/cases.json, which every wrapper runs: the reply to each request must be the
// same JSON, whatever the order of the keys.
func TestSharedCases(t *testing.T) {
	call := realCall(t)
	data := must(os.ReadFile("../tests/cases.json"))(t)
	var cases []struct {
		Name string          `json:"name"`
		In   json.RawMessage `json:"in"`
		Out  json.RawMessage `json:"out"`
	}
	check(t, json.Unmarshal(data, &cases))
	if len(cases) == 0 {
		t.Fatal("no cases")
	}
	for _, c := range cases {
		t.Run(c.Name, func(t *testing.T) {
			reply := must(call(context.Background(), c.In))(t)
			if !reflect.DeepEqual(values(t, reply), values(t, c.Out)) {
				t.Errorf("\n got: %s\nwant: %s", reply, c.Out)
			}
		})
	}
}
