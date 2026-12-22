; The web server that gets shot.
;
; This file is the whole arena: machine state, code, page text, counters,
; request buffer and stack. There is no memory anywhere else that the program
; uses, and any bit of this can be flipped while it runs.
;
;   GET /             a fixed page
;   GET /visits       a counter that must survive between requests
;   GET /prime?n=97   a small calculation

.region cpu
    .space 64                   ; r0 to r15
    .word start                 ; program counter
    .word stack_end             ; stack pointer

; ---------------------------------------------------------------------------
.region code
start:
    li   r1, request
    li   r2, ROOM
    recv r1, r2                 ; r2 = length of the request
    add  r3, r1, r2
    li   r4, 0
    st8  r4, [r3]               ; end the request with a zero byte
    call route
    jmp  start

; Decides what to answer.
route:
    li   r1, request
    ld32 r2, [r1]
    li   r3, word_get
    ld32 r3, [r3]
    jne  r2, r3, bad_method
    addi r5, r1, 4              ; r5 = the path

    li   r6, path_home
    call match
    jnz  r7, home
    li   r6, path_visits
    call match
    jnz  r7, visits
    li   r6, path_prime
    call match
    jnz  r7, prime

    li   r10, status_404
    li   r11, status_404_end-status_404
    li   r12, text_404
    li   r13, text_404_end-text_404
    jmp  reply_text

bad_method:
    li   r10, status_405
    li   r11, status_405_end-status_405
    li   r12, text_405
    li   r13, text_405_end-text_405
    jmp  reply_text

home:
    li   r10, status_200
    li   r11, status_200_end-status_200
    li   r12, text_home
    li   r13, text_home_end-text_home
    jmp  reply_text

visits:
    li   r1, counter
    ld32 r3, [r1]
    addi r3, r3, 1
    st32 r3, [r1]
    li   r12, text_visits
    li   r13, text_visits_end-text_visits
    li   r14, text_end
    li   r15, text_end_end-text_end
    jmp  reply_number

; r8 points just after "/prime".
prime:
    ld8  r2, [r8]
    li   r1, '?'
    jne  r2, r1, bad_number
    ld8  r2, [r8+1]
    li   r1, 'n'
    jne  r2, r1, bad_number
    ld8  r2, [r8+2]
    li   r1, '='
    jne  r2, r1, bad_number
    addi r8, r8, 3
    addi r9, r8, 7              ; at most seven digits
    li   r3, 0                  ; r3 = the number
    li   r4, 10
prime_digit:
    ld8  r2, [r8]
    li   r1, ' '
    jeq  r2, r1, prime_parsed
    jge  r8, r9, bad_number
    addi r2, r2, -48            ; '0' is 48; anything below wraps to a big value
    jge  r2, r4, bad_number
    mul  r3, r3, r4
    add  r3, r3, r2
    addi r8, r8, 1
    jmp  prime_digit
prime_parsed:
    li   r1, 2
    jlt  r3, r1, prime_no
prime_try:                      ; r1 = the divisor being tried
    mul  r2, r1, r1
    jlt  r3, r2, prime_yes
    remu r2, r3, r1
    jz   r2, prime_no
    addi r1, r1, 1
    jmp  prime_try
prime_yes:
    li   r14, text_is_prime
    li   r15, text_is_prime_end-text_is_prime
    jmp  prime_reply
prime_no:
    li   r14, text_not_prime
    li   r15, text_not_prime_end-text_not_prime
prime_reply:
    li   r12, text_number
    li   r13, text_number_end-text_number
    jmp  reply_number

bad_number:
    li   r10, status_400
    li   r11, status_400_end-status_400
    li   r12, text_400
    li   r13, text_400_end-text_400
    jmp  reply_text

; Does the path at r5 equal the text at r6? Sets r7 to 1 or 0, and r8 to the
; first byte after the match.
match:
    mov  r8, r5
match_next:
    ld8  r1, [r6]
    jz   r1, match_end
    ld8  r2, [r8]
    jne  r1, r2, match_no
    addi r6, r6, 1
    addi r8, r8, 1
    jmp  match_next
match_end:
    ld8  r2, [r8]
    li   r7, 1
    li   r1, ' '
    jeq  r1, r2, match_done
    li   r1, '?'
    jeq  r1, r2, match_done
match_no:
    li   r7, 0
match_done:
    ret

; Sends status r10 (length r11) and body r12 (length r13).
reply_text:
    li   r14, 0
    li   r15, 0
    li   r9, 0                  ; no number
    jmp  reply

; Sends status 200 and the body r12 (length r13), the number r3, r14 (length r15).
reply_number:
    li   r10, status_200
    li   r11, status_200_end-status_200
    li   r4, number_end
    call digits
    mov  r8, r4
    mov  r9, r5
reply:
    add  r3, r13, r15
    add  r3, r3, r9
    li   r4, length_end
    call digits                 ; the Content-Length
    send r10, r11
    li   r1, headers
    li   r2, headers_end-headers
    send r1, r2
    send r4, r5
    li   r1, blank_line
    li   r2, 4
    send r1, r2
    send r12, r13
    send r8, r9
    send r14, r15
    ret

; Writes r3 as decimal text that ends just before address r4.
; Leaves the start in r4 and the length in r5.
digits:
    mov  r5, r4
    li   r6, 10
digits_next:
    remu r7, r3, r6
    divu r3, r3, r6
    addi r7, r7, 48
    addi r4, r4, -1
    st8  r7, [r4]
    jnz  r3, digits_next
    sub  r5, r5, r4
    ret

; ---------------------------------------------------------------------------
.region text
word_get:           .ascii "GET "
path_home:          .ascii "/\0"
path_visits:        .ascii "/visits\0"
path_prime:         .ascii "/prime\0"

status_200:         .ascii "HTTP/1.1 200 OK\r\n"
status_200_end:
status_400:         .ascii "HTTP/1.1 400 Bad Request\r\n"
status_400_end:
status_404:         .ascii "HTTP/1.1 404 Not Found\r\n"
status_404_end:
status_405:         .ascii "HTTP/1.1 405 Method Not Allowed\r\n"
status_405_end:
headers:            .ascii "Content-Type: text/html\r\nContent-Length: "
headers_end:
blank_line:         .ascii "\r\n\r\n"

text_home:
    .ascii "<!doctype html><title>Still here</title>\n"
    .ascii "<h1>Still here.</h1>\n"
    .ascii "<p>This page, the code that sends it and the registers that run it "
    .ascii "all sit in one small block of memory. Someone may be shooting at it "
    .ascii "right now.</p>\n"
    .ascii "<p><a href=\"visits\">Count a visit</a> or "
    .ascii "<a href=\"prime?n=7919\">check a prime</a>.</p>\n"
text_home_end:
text_visits:        .ascii "<!doctype html><p>Visit number "
text_visits_end:
text_number:        .ascii "<!doctype html><p>"
text_number_end:
text_is_prime:      .ascii " is prime.</p>\n"
text_is_prime_end:
text_not_prime:     .ascii " is not prime.</p>\n"
text_not_prime_end:
text_end:           .ascii ".</p>\n"
text_end_end:
text_400:           .ascii "<!doctype html><p>Ask for /prime?n= and up to 7 digits.</p>\n"
text_400_end:
text_404:           .ascii "<!doctype html><p>Nothing here.</p>\n"
text_404_end:
text_405:           .ascii "<!doctype html><p>Only GET works here.</p>\n"
text_405_end:

; ---------------------------------------------------------------------------
.region state
counter:            .word 0
                    .space 10
number_end:
                    .space 10
length_end:

; ---------------------------------------------------------------------------
.region request
.equ ROOM, 127
request:            .space ROOM+1

; ---------------------------------------------------------------------------
.region stack
                    .space 32
stack_end:
