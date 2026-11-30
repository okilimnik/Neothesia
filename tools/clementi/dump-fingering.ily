% Included via `lilypond -dinclude-settings=dump-fingering.ily`. Prints one line per
% note to the log:
%   NOTE <voice> <staff> <moment> <midi pitch> <length> <tied 0/1> <digits...>
%   CHORD <voice> <staff> <moment> <digits...>   (fingerings written after a chord)
% Moments and lengths are in whole notes. Grace notes are skipped.

#(define (fing-digits events)
   (filter-map
    (lambda (a)
      (and (ly:in-event-class? a 'fingering-event)
           (ly:event-property a 'digit #f)))
    events))

#(define (fing-length dur)
   (let ((log (ly:duration-log dur))
         (dots (ly:duration-dot-count dur)))
     (* (expt 2 (- log))
        (- 2 (expt 2 (- dots)))
        (ly:duration-scale dur))))

#(define (fing-join xs)
   (string-join (map (lambda (x) (format #f "~a" x)) xs) " "))

#(define (fing-dump-engraver context)
   (let ((notes '())
         (chord-digits '()))
     (make-engraver
      (listeners
       ((note-event engraver event)
        (set! notes (cons event notes)))
       ((fingering-event engraver event)
        (let ((d (ly:event-property event 'digit #f)))
          (if d (set! chord-digits (cons d chord-digits))))))
      ((stop-translation-timestep engraver)
       (let* ((now (ly:context-current-moment context))
              (staff (ly:context-find context 'Staff))
              (staff-id (if staff (ly:context-id staff) "?"))
              (voice (number->string (object-address context) 16))
              (time (exact->inexact (ly:moment-main now))))
         (if (and (pair? notes) (zero? (ly:moment-grace now)))
             (begin
               (for-each
                (lambda (ev)
                  (let* ((pitch (ly:event-property ev 'pitch))
                         (dur (ly:event-property ev 'duration))
                         (arts (ly:event-property ev 'articulations '()))
                         (tied (any (lambda (a) (ly:in-event-class? a 'tie-event)) arts)))
                    (ly:message "NOTE\t~a\t~a\t~a\t~a\t~a\t~a\t~a"
                                voice staff-id time
                                (+ 60 (ly:pitch-semitones pitch))
                                (exact->inexact (fing-length dur))
                                (if tied 1 0)
                                (fing-join (fing-digits arts)))))
                (reverse notes))
               (if (pair? chord-digits)
                   (ly:message "CHORD\t~a\t~a\t~a\t~a"
                               voice staff-id time (fing-join (reverse chord-digits)))))))
       (set! notes '())
       (set! chord-digits '())))))

\layout {
  \context {
    \Voice
    \consists #fing-dump-engraver
  }
}
