# Coolify: Base Directory "/website", Build Pack "Dockerfile", Port 80.
FROM node:22-alpine AS build
WORKDIR /website
ARG SITE_URL=""
COPY . .
RUN SITE_URL="$SITE_URL" node build.mjs

FROM nginx:1.28-alpine
# Setzt NGINX_LOCAL_RESOLVERS aus der resolv.conf des Containers.
ENV NGINX_ENTRYPOINT_LOCAL_RESOLVERS=1
COPY nginx.conf.template /etc/nginx/templates/default.conf.template
COPY --from=build /website/dist /usr/share/nginx/html
