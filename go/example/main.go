// Recall, learn, undo and statistics with a scripted model: no key and no network. Build the core
// first, then run it from the folder of the module:
//
//	cargo build --release --target wasm32-unknown-unknown
//	go run ./example
package main

import (
	"context"
	"fmt"
	"log"
	"os"
	"time"

	quipuembed "github.com/limeflash/quipu-embed/go"
	"github.com/limeflash/quipu-embed/go/embedtest"
)

const answer = `{"said":["не любит ужасы"],"changes":[{"do":"add",` +
	`"text":"Не любит фильмы ужасов","quote":"ужасы я не люблю"}]}`

func main() {
	if err := run(context.Background()); err != nil {
		log.Fatal(err)
	}
}

func run(ctx context.Context) error {
	path := os.Getenv("QUIPU_EMBED_WASM")
	if path == "" {
		path = "../target/wasm32-unknown-unknown/release/quipu_embed.wasm"
	}
	wasm, err := os.ReadFile(path)
	if err != nil {
		return fmt.Errorf("build the core first, or set QUIPU_EMBED_WASM: %w", err)
	}
	memory, err := quipuembed.New(quipuembed.Options{
		Wasm:  wasm,
		Store: embedtest.NewStore(),
		Model: embedtest.NewModel(embedtest.Reply{Text: answer}).Ask,
	})
	if err != nil {
		return err
	}
	defer memory.Close()

	reader, err := memory.ForUser("reader")
	if err != nil {
		return err
	}
	message := "Посоветуй кино на вечер, только ужасы я не люблю."

	// Without the model: should the app wait for Learn before it answers? This first call also
	// compiles the core, so that the Recall below is within its limit.
	fmt.Printf("asks %q\n", memory.Asks(ctx, message))

	recalled := reader.Recall(ctx, message)
	fmt.Printf("recall %q, error %v\n", recalled.Block, recalled.Err)
	learned := reader.Learn(ctx, quipuembed.LearnInput{Message: message, From: "conversation-1"})
	if learned.Err != nil {
		return learned.Err
	}
	for _, change := range learned.Changes {
		fmt.Printf("learn %s %q\n", change.Do, change.Text)
	}
	recalled = reader.Recall(ctx, "А что почитать?")
	fmt.Printf("recall %q, error %v\n", recalled.Block, recalled.Err)

	numbers := make([]int64, len(learned.Changes))
	for i, change := range learned.Changes {
		numbers[i] = change.N
	}
	undone, err := reader.Undo(ctx, numbers)
	if err != nil {
		return err
	}
	fmt.Printf("undone %d change(s)\n", len(undone.Undone))

	today := time.Now().UTC().Format(time.DateOnly)
	stats, err := reader.Stats(ctx, quipuembed.Period{From: today, To: today})
	if err != nil {
		return err
	}
	fmt.Printf("statistics: %d answers, %d with memory, %d added, %d undone, %d notes\n",
		stats.Totals.Answers, stats.Totals.WithMemory, stats.Totals.Added, stats.Totals.Undone,
		stats.Notes.Total)
	return nil
}
