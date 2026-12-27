package quipuembed

import (
	"context"
	"errors"
	"time"
)

// within runs work for at most limit, or until ctx is done. Work that ignores its context is left
// behind: it must write nothing once its context is done, and nothing the caller reads unguarded.
func within[T any](
	ctx context.Context, limit time.Duration, work func(context.Context) (T, error),
) (T, error) {
	var none T
	if done := ctx.Err(); done != nil {
		return none, stopped(done)
	}
	ctx, cancel := context.WithTimeout(ctx, limit)
	defer cancel()

	type result struct {
		value T
		err   error
	}
	results := make(chan result, 1)
	go func() {
		var got result
		returned := false
		// The app cannot guard this goroutine, so a panic here would end its program.
		defer func() {
			if recovered := recover(); recovered != nil {
				got = result{err: &Error{Code: CodeCore, Err: panicked(recovered)}}
			} else if !returned {
				got = result{err: &Error{Code: CodeCore, Err: errors.New("the goroutine was ended")}}
			}
			results <- got
		}()
		got.value, got.err = work(ctx)
		returned = true
	}()

	select {
	case got := <-results:
		return got.value, got.err
	case <-ctx.Done():
		// A result that is already there is taken.
		select {
		case got := <-results:
			return got.value, got.err
		default:
			return none, stopped(ctx.Err())
		}
	}
}
