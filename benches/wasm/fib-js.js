// Recursive calls. The same algorithm as fib.js, in JavaScript.
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
fib(30);
