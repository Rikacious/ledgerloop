# Build the dashboard with node, serve it with nginx (web/nginx.conf).
FROM node:22-alpine AS build
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY . .
RUN npm run build

FROM nginx:1.29-alpine
COPY nginx.conf /etc/nginx/conf.d/default.conf
# Writes the sign-in file from DASHBOARD_USER / DASHBOARD_PASSWORD at start.
COPY --chmod=755 40-basic-auth.sh /docker-entrypoint.d/40-basic-auth.sh
COPY --from=build /app/dist /usr/share/nginx/html
