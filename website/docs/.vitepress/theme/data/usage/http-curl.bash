# Start the server from the example above first (eris run server.ers)

curl http://127.0.0.1:8080/ping
# pong

curl "http://127.0.0.1:8080/api/items?limit=3"
# {"items":["a","b"],"limit":3}

curl -X POST http://127.0.0.1:8080/echo \
  -H "Content-Type: text/plain" \
  -d "hello"
# body=hello type=text/plain

curl -X DELETE http://127.0.0.1:8080/api/items/1
# deleted

curl -i http://127.0.0.1:8080/missing
# HTTP/1.1 404 Not Found ...
