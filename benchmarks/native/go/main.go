package main

/*
#include <stdint.h>
#include <stddef.h>
*/
import "C"

import (
	"runtime"
	"runtime/cgo"
	"unsafe"

	graptorq "github.com/mstephenholl/graptor-q"
	xssnick "github.com/xssnick/raptorq"
)

func init() {
	// Keep Go execution strictly single-threaded on the pinned benchmark core.
	runtime.GOMAXPROCS(1)
}

type graptorqEncHolder struct {
	enc *graptorq.BlockEncoder
	buf []byte
}

type xssnickEncHolder struct {
	enc *xssnick.Encoder
}

//export rq_graptorq_prepare
func rq_graptorq_prepare(
	k C.uint32_t,
	t C.size_t,
	srcPtr *C.uint8_t,
	outPtr *C.uint8_t,
	cached C.int,
) C.int {
	symSize := int(t)
	total := int(k) * symSize
	src := unsafe.Slice((*byte)(unsafe.Pointer(srcPtr)), total)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), symSize)

	var enc *graptorq.BlockEncoder
	var err error
	if cached != 0 {
		enc, err = graptorq.NewBlockEncoder(src, symSize, graptorq.WithConcurrency(1))
	} else {
		enc, err = graptorq.NewBlockEncoder(src, symSize, graptorq.WithConcurrency(1), graptorq.WithoutPlanCache())
	}
	if err != nil {
		return -1
	}
	if err = enc.Prepare(); err != nil {
		return -2
	}
	res, err := enc.AppendSymbol(out[:0], uint32(k))
	if err != nil || len(res) != symSize {
		return -3
	}
	if &res[0] != &out[0] {
		copy(out, res)
	}
	return 0
}

//export rq_graptorq_enc_new
func rq_graptorq_enc_new(k C.uint32_t, t C.size_t, srcPtr *C.uint8_t) C.uintptr_t {
	symSize := int(t)
	total := int(k) * symSize
	src := unsafe.Slice((*byte)(unsafe.Pointer(srcPtr)), total)
	owned := make([]byte, total)
	copy(owned, src)
	enc, err := graptorq.NewBlockEncoder(owned, symSize, graptorq.WithConcurrency(1))
	if err != nil {
		return 0
	}
	if err = enc.Prepare(); err != nil {
		return 0
	}
	holder := &graptorqEncHolder{
		enc: enc,
		buf: make([]byte, 0, symSize*64),
	}
	return C.uintptr_t(cgo.NewHandle(holder))
}

//export rq_graptorq_enc_repairs
func rq_graptorq_enc_repairs(
	handle C.uintptr_t,
	firstEsi C.uint32_t,
	count C.uint32_t,
	outPtr *C.uint8_t,
) C.int {
	h := cgo.Handle(handle).Value().(*graptorqEncHolder)
	symSize := h.enc.SymbolSize()
	n := int(count)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), n*symSize)
	res, err := h.enc.AppendSymbols(out[:0], uint32(firstEsi), n)
	if err != nil || len(res) != n*symSize {
		return -1
	}
	if n > 0 && &res[0] != &out[0] {
		copy(out, res)
	}
	return 0
}

//export rq_graptorq_enc_free
func rq_graptorq_enc_free(handle C.uintptr_t) {
	if handle != 0 {
		cgo.Handle(handle).Delete()
	}
}

//export rq_graptorq_decode
func rq_graptorq_decode(
	k C.uint32_t,
	t C.size_t,
	esisPtr *C.uint32_t,
	symsPtr *C.uint8_t,
	count C.size_t,
	outPtr *C.uint8_t,
) C.int {
	symSize := int(t)
	total := int(k) * symSize
	n := int(count)
	esis := unsafe.Slice((*uint32)(unsafe.Pointer(esisPtr)), n)
	syms := unsafe.Slice((*byte)(unsafe.Pointer(symsPtr)), n*symSize)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), total)

	dec, err := graptorq.NewBlockDecoder(total, symSize, graptorq.WithConcurrency(1))
	if err != nil {
		return -1
	}
	for i := 0; i < n; i++ {
		off := i * symSize
		if _, err = dec.AddSymbol(esis[i], syms[off:off+symSize]); err != nil {
			return -2
		}
	}
	if err = dec.Decode(); err != nil {
		return -3
	}
	res, err := dec.AppendSource(out[:0])
	if err != nil || len(res) != total {
		return -4
	}
	if total > 0 && &res[0] != &out[0] {
		copy(out, res)
	}
	return 0
}

//export rq_graptorq_object_encode
func rq_graptorq_object_encode(
	z C.uint8_t,
	k C.uint32_t,
	t C.size_t,
	objPtr *C.uint8_t,
	outRepairsPtr *C.uint8_t,
) C.int {
	symSize := int(t)
	blocks := int(z)
	total := blocks * int(k) * symSize
	obj := unsafe.Slice((*byte)(unsafe.Pointer(objPtr)), total)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outRepairsPtr)), blocks*symSize)

	oti := graptorq.OTI{
		TransferLength: uint64(total),
		SymbolSize:     uint16(symSize),
		SourceBlocks:   uint8(z),
		SubBlocks:      1,
		Alignment:      1,
	}
	// Fresh per-object plan cache matching raptor-q ObjectEncoder and cberner Encoder::new.
	cache := graptorq.NewPlanCache(64 << 20)
	enc, err := graptorq.NewEncoder(obj, oti, graptorq.WithConcurrency(1), graptorq.WithPlanCache(cache))
	if err != nil {
		return -1
	}
	for sbn := 0; sbn < blocks; sbn++ {
		dst := out[sbn*symSize : (sbn+1)*symSize]
		res, err := enc.AppendSymbol(dst[:0], graptorq.PayloadID{SBN: uint8(sbn), ESI: uint32(k)})
		if err != nil || len(res) != symSize {
			return -2
		}
		if &res[0] != &dst[0] {
			copy(dst, res)
		}
	}
	return 0
}

//export rq_graptorq_object_decode
func rq_graptorq_object_decode(
	z C.uint8_t,
	k C.uint32_t,
	t C.size_t,
	sbnsPtr *C.uint8_t,
	esisPtr *C.uint32_t,
	symsPtr *C.uint8_t,
	count C.size_t,
	outPtr *C.uint8_t,
) C.int {
	symSize := int(t)
	blocks := int(z)
	total := blocks * int(k) * symSize
	n := int(count)
	sbns := unsafe.Slice((*uint8)(unsafe.Pointer(sbnsPtr)), n)
	esis := unsafe.Slice((*uint32)(unsafe.Pointer(esisPtr)), n)
	syms := unsafe.Slice((*byte)(unsafe.Pointer(symsPtr)), n*symSize)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), total)

	oti := graptorq.OTI{
		TransferLength: uint64(total),
		SymbolSize:     uint16(symSize),
		SourceBlocks:   uint8(z),
		SubBlocks:      1,
		Alignment:      1,
	}
	dec, err := graptorq.NewDecoder(oti, graptorq.WithConcurrency(1))
	if err != nil {
		return -1
	}
	for i := 0; i < n; i++ {
		off := i * symSize
		done, err := dec.AddSymbol(graptorq.PayloadID{SBN: sbns[i], ESI: esis[i]}, syms[off:off+symSize])
		if err != nil {
			return -2
		}
		if done {
			break
		}
	}
	if !dec.Decoded() {
		return -3
	}
	res, err := dec.AppendObject(out[:0])
	if err != nil || len(res) != total {
		return -4
	}
	if total > 0 && &res[0] != &out[0] {
		copy(out, res)
	}
	return 0
}

//export rq_xssnick_prepare
func rq_xssnick_prepare(
	k C.uint32_t,
	t C.size_t,
	srcPtr *C.uint8_t,
	outPtr *C.uint8_t,
) C.int {
	symSize := int(t)
	total := int(k) * symSize
	src := unsafe.Slice((*byte)(unsafe.Pointer(srcPtr)), total)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), symSize)

	rq := xssnick.NewRaptorQ(uint32(symSize))
	enc, err := rq.CreateEncoder(src)
	if err != nil {
		return -1
	}
	rep := enc.GenSymbol(uint32(k))
	if len(rep) != symSize {
		return -2
	}
	copy(out, rep)
	return 0
}

//export rq_xssnick_enc_new
func rq_xssnick_enc_new(k C.uint32_t, t C.size_t, srcPtr *C.uint8_t) C.uintptr_t {
	symSize := int(t)
	total := int(k) * symSize
	src := unsafe.Slice((*byte)(unsafe.Pointer(srcPtr)), total)
	owned := make([]byte, total)
	copy(owned, src)
	rq := xssnick.NewRaptorQ(uint32(symSize))
	enc, err := rq.CreateEncoder(owned)
	if err != nil {
		return 0
	}
	return C.uintptr_t(cgo.NewHandle(&xssnickEncHolder{enc: enc}))
}

//export rq_xssnick_enc_repairs
func rq_xssnick_enc_repairs(
	handle C.uintptr_t,
	firstEsi C.uint32_t,
	count C.uint32_t,
	outPtr *C.uint8_t,
) C.int {
	h := cgo.Handle(handle).Value().(*xssnickEncHolder)
	n := int(count)
	first := uint32(firstEsi)
	firstSym := h.enc.GenSymbol(first)
	symSize := len(firstSym)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), n*symSize)
	if n == 0 {
		return 0
	}
	copy(out[:symSize], firstSym)
	for i := 1; i < n; i++ {
		sym := h.enc.GenSymbol(first + uint32(i))
		copy(out[i*symSize:(i+1)*symSize], sym)
	}
	return 0
}

//export rq_xssnick_enc_free
func rq_xssnick_enc_free(handle C.uintptr_t) {
	if handle != 0 {
		cgo.Handle(handle).Delete()
	}
}

//export rq_xssnick_decode
func rq_xssnick_decode(
	k C.uint32_t,
	t C.size_t,
	esisPtr *C.uint32_t,
	symsPtr *C.uint8_t,
	count C.size_t,
	outPtr *C.uint8_t,
) C.int {
	symSize := int(t)
	total := int(k) * symSize
	n := int(count)
	esis := unsafe.Slice((*uint32)(unsafe.Pointer(esisPtr)), n)
	syms := unsafe.Slice((*byte)(unsafe.Pointer(symsPtr)), n*symSize)
	out := unsafe.Slice((*byte)(unsafe.Pointer(outPtr)), total)

	rq := xssnick.NewRaptorQ(uint32(symSize))
	dec, err := rq.CreateDecoder(uint32(total))
	if err != nil {
		return -1
	}
	for i := 0; i < n; i++ {
		off := i * symSize
		canTry, err := dec.AddSymbol(esis[i], syms[off:off+symSize])
		if err != nil {
			return -2
		}
		if canTry {
			ok, err := dec.DecodeInto(out)
			if err != nil {
				return -3
			}
			if ok {
				return 0
			}
		}
	}
	ok, err := dec.DecodeInto(out)
	if err != nil || !ok {
		return -4
	}
	return 0
}

//export rq_go_memstats
func rq_go_memstats(outMallocs *C.uint64_t, outTotalAlloc *C.uint64_t) {
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	*outMallocs = C.uint64_t(m.Mallocs)
	*outTotalAlloc = C.uint64_t(m.TotalAlloc)
}

func main() {}
